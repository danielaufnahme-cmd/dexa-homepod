//! Study Hub: the 18 learning tools, Ask Dexa, Ask My Classes and the note viewer on one screen (`Event::StudyHub`).
//!
//! The state machine lives in `studyhub_engine/` (pure, tested without the model), the offline data in
//! `studyhub_ref/`, the pure helpers in `studyhub_tools/`. This file connects them to the bus: it handles
//! `Command::Hub*` / `AskDexa`, runs the model, camera, calendar, clipboard and file effects, and keeps the clocks
//! (drill, oral exam, mock exam, speed reader, radar-verified subject balance).
//!
//! Silent rule: nothing here ever sends `Command::Speak` or `PlayChime` while `school::audio_allowed()` is false, and a
//! typed Ask Dexa question is never spoken at all.

mod ask;
mod clocks;
mod commands;
mod effects;
mod state;
mod tiles;

#[allow(unused_imports)]
pub use ask::{assemble_ask_prompt, material_text, mistakes_material};
#[allow(unused_imports)]
pub use clocks::spawn;
#[allow(unused_imports)]
pub use tiles::tile_list;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use super::schooltypes::{HubScreen, LlmAnswer};
use super::studyhub_engine::*;
use super::studyhub_tools::*;
use crate::bus::Bus;

/// A replacement for the model call (tests): (system, user) → answer.
pub type LlmFuture = Pin<Box<dyn Future<Output = anyhow::Result<LlmAnswer>> + Send>>;
pub type LlmFn = Arc<dyn Fn(String, String) -> LlmFuture + Send + Sync>;

pub(super) static KNOB_CAPTURED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The open tool uses the knob itself ("wpm" or "pick"): turning it sends `Command::HubKnob`, a short press
/// `Command::HubChip("ok")` (confirm the highlighted option, or pause / resume the speed reader).
pub fn knob_captured() -> bool {
    KNOB_CAPTURED.load(std::sync::atomic::Ordering::Relaxed)
}

pub(super) fn captures_knob(s: &HubScreen) -> bool {
    s.open && !s.knob.is_empty()
}

pub(super) struct Inner {
    pub(super) store: Store,
    pub(super) session: Option<Session>,
    /// Counts user actions: an answer for an older one is dropped.
    pub(super) seq: u64,
    /// Counts speed-reader runs: an older ticker stops.
    pub(super) rsvp_gen: u64,
    pub(super) dirty: bool,
    pub(super) ticks: u32,
}

pub struct StudyHub {
    pub(super) bus: Bus,
    pub(super) path: PathBuf,
    pub(super) inner: Mutex<Inner>,
    pub(super) llm: Mutex<Option<LlmFn>>,
}

#[cfg(test)]
mod tests;
