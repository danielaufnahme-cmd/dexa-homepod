//! Class lecture recorder and CalDAV test calendar engine.
//!
//! Three ways in: the microphone (`Command::LectureToggle`, 50 s WAV chunks like the meeting recorder), recordings and
//! whiteboard photos sent to the private Matrix chat as `#lecture <Subject>`, and YouTube / audio files from the PC.
//! Every chunk is cleaned with ffmpeg (muffled pencil-case mic), transcribed by Deepgram nova-3 (profanity filter,
//! speakers, automatic language), and the raw audio is deleted the moment its text exists. When the class is over the
//! transcript becomes one Cornell note (`Study/<Subject>/YYYY-MM-DD_<topic>.md` + `.json`) written by Claude Sonnet 5.5;
//! then everything left of the session is deleted. Lecture audio is never kept, and nothing can switch that on.
//! The REC state is always visible (`Event::Lecture`); the recorder is silent: toasts only, never speech or a chime.
//!
//! The calendar half reads the CalDAV events, links exams to the notes of their subject, fires the 7 / 3 / 1 day prep
//! packs once each, merges notes into a master cheat sheet and answers "Ask My Classes" searches.
//!
//! Config: `[lectures]` ([`LecturesConfig`]) and the optional `[school.timetable]` ([`SchoolTimetableHolder`]).
//! Idle without a microphone, Deepgram key or calendar login. Pure parts: `lectures_notes/`, `lectures_exams.rs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::lectures_exams::{self as ex, ExamRec};
use super::lectures_notes::{self as nt, ChunkText, Cornell, Section};
use super::meetings::{assemble_transcript, parse_deepgram, ChunkWriter, Utterance, SAMPLE_RATE};
use super::schooltypes::{
    ask_llm, ask_llm_vision, CalendarProposal, ClassContext, ExamBundle, LectureView, NoteBrief,
    StudyOverview,
};
use super::ServiceState;
use crate::bus::{Bus, Command, Event};
use crate::config::Config;

mod calendar;
mod context;
mod imports;
mod model;
mod notes;
mod prep;
mod recording;
mod search;
mod service;
mod worker;

use self::calendar::*;
pub use self::context::*;
pub use self::imports::*;
pub use self::model::*;
pub use self::prep::*;
pub use self::recording::*;
pub use self::service::*;
use self::worker::*;

static RECORDING: AtomicBool = AtomicBool::new(false);

/// A class recording is running right now (the input lock, the camera gate and the mute follow this).
pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

/// A forgotten recording stops by itself.
const MAX_RECORDING: Duration = Duration::from_secs(4 * 3600);
/// The most transcript text sent to the model.
const MAX_TRANSCRIPT_CHARS: usize = 120_000;

/// `#lecture Physics https://youtu.be/abc` -> (link, "Physics"). `None` without the tag or without a link.
pub fn parse_pc_lecture(text: &str) -> Option<(String, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let tag = words
        .iter()
        .position(|w| w.eq_ignore_ascii_case("#lecture"))?;
    let url = words
        .iter()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))?;
    let subject: Vec<&str> = words[tag + 1..]
        .iter()
        .copied()
        .take_while(|w| !w.starts_with('#'))
        .filter(|w| w != url)
        .collect();
    Some(((*url).to_owned(), subject.join(" ")))
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // Commands.
    let mut commands = st.bus.subscribe_commands();
    let st_cmd = st.clone();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let st = st_cmd;
        loop {
            match commands.recv().await {
                Ok(Command::LectureToggle { subject }) => {
                    if let Err(e) = toggle(&st, &subject) {
                        tracing::warn!("lectures: {e:#}");
                        st.bus.emit(Event::Toast(format!("{e}")));
                    }
                }
                Ok(Command::LectureConfused) => {
                    // Only while a class is recorded: anywhere else the double click means something else.
                    if st.lectures.add_marker().is_some() {
                        st.bus.emit(Event::Toast("❓ Marked: confused here".into()));
                        st.lectures.emit();
                    }
                }
                Ok(Command::LectureCalendar { id, add }) => add_to_calendar(&st, &id, add).await,
                Ok(Command::UiReady) => {
                    st.lectures.emit_all(&st);
                    let stale = st
                        .lectures
                        .last_calendar
                        .lock()
                        .unwrap()
                        .is_none_or(|t| t.elapsed() > Duration::from_secs(120));
                    if stale {
                        let st2 = st.clone();
                        tokio::spawn(async move { refresh_calendar(&st2).await });
                    }
                }
                Ok(Command::Quit) => break,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
    // A lecture link typed in the PC companion's chat: `#lecture Physics https://youtu.be/...`.
    let mut events = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match events.recv().await {
                Ok(Event::PcChat { text }) => {
                    if let Some((url, subject)) = parse_pc_lecture(&text) {
                        let st = st_ev.clone();
                        tokio::spawn(async move {
                            let msg = match import_url(&st, &url, &subject).await {
                                Ok(_) => "Lecture received, the note is on its way".to_owned(),
                                Err(e) => format!("Lecture not imported: {e}"),
                            };
                            st.bus.emit(Event::Toast(msg));
                        });
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
    // Transcripts and notes.
    rt.spawn(run_worker(st.clone()));
    // Calendar: every few minutes, idle without a login.
    rt.spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        let mut tick = tokio::time::interval(Duration::from_secs(
            st.lectures.cfg.calendar_poll_minutes.max(1) * 60,
        ));
        loop {
            tick.tick().await;
            refresh_calendar(&st).await;
        }
    });
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests;
