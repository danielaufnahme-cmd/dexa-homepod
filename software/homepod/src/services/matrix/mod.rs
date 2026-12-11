//! Matrix bot over the plain client-server HTTP API (no SDK): the owner can ask the HomePod things
//! and give it a few commands from the Matrix app.
//!
//! ```toml
//! [matrix]
//! homeserver = "https://matrix.example.org"
//! user_id = "@dexa:example.org"          # the bot's own account (its messages are ignored)
//! owner = "@me:example.org"              # the only sender obeyed by default
//! allowed_senders = []                   # extra senders (same rules as the owner)
//! allowed_rooms = []                     # empty = any room the allowed senders write in
//! notify_room = ""                       # where alerts go; default: the first allowed room, else the room the owner last wrote in
//! command_session_minutes = 10
//! listen_passphrase = "listen mode"
//! # voice calls (cargo feature "calls"; without it every call is politely rejected)
//! calls_enabled = true
//! turn = true                            # ask the homeserver for its TURN/STUN servers (/voip/turnServer)
//! stun_fallback = []                     # e.g. ["stun:stun.example.org:3478"], used when the homeserver has none
//! call_answer_timeout_secs = 15          # building the answer (address discovery) may take this long
//! call_connect_timeout_secs = 30         # after answering, audio must flow within this time
//! call_no_media_secs = 30                # no audio from the caller for this long = hang up
//! call_max_minutes = 60
//! call_mute_alarms = false               # alarms and timers still ring in the room during a call
//! listen_in_enabled = true
//! listen_max_minutes = 30
//! ```
//! Secrets: `MATRIX_ACCESS_TOKEN`, and `MATRIX_CMD_PASSWORD_HASH` (an Argon2id PHC string or `sha256:<hex>`;
//! make one with `homepod --hash-password`). No token = this service idles.
//!
//! Messages: `/status`, `/temps` (open), `/hotspot on|off`, `/backup`, `/pc-on`, `/pc-restart` (need the
//! command password: `/<cmd> <password>`, or `/auth <password>` for a session), `#later` / `#desktop` (queue for
//! the desktop), anything else is answered as text by the assistant WITHOUT tools.
//!
//! Only unencrypted rooms work in this version. Encrypted rooms are logged and shown in the web panel.
//!
//! Voice calls (legacy 1:1 `m.call.*`, version 0 and 1, built with the cargo feature `calls`): only the owner
//! (the same allow-list as commands), only in unencrypted rooms. The HomePod answers, transcribes the caller,
//! lets the assistant reply (read-only tools only) and speaks the reply ONLY into the call: the room speaker
//! stays silent for the whole call (`CallSession::speaker_muted`, enforced in `voice::tts`). Saying the
//! listen passphrase starts listen-in (the room microphone goes into the call, LED + screen badge on). Media
//! (WebRTC, Opus) lives in `matrix_call.rs`. MatrixRTC / Element Call group calls are NOT supported.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bus::{Bus, Event};
use crate::services::link::ct_eq;
use crate::services::ServiceState;

mod api;
mod bot;
mod call_flow;
mod call_rules;
mod call_runtime;
mod commands;
mod host;
mod later;
mod messages;
mod password;
mod speech;
mod sync;

pub use self::api::*;
pub use self::bot::*;
pub use self::call_rules::*;
pub use self::call_runtime::*;
pub use self::commands::*;
pub use self::host::*;
pub use self::later::*;
pub use self::password::*;
use self::speech::*;
pub use self::sync::*;

pub const MAX_ATTEMPTS: u32 = 5;
pub const LOCKOUT_SECS: u64 = 15 * 60;
const SYNC_TIMEOUT_MS: u64 = 30_000;
const MAX_LATER: usize = 200;
const MAX_REPLY_CHARS: usize = 3500;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MatrixConfig {
    pub homeserver: String,
    pub user_id: String,
    pub owner: String,
    pub allowed_senders: Vec<String>,
    pub allowed_rooms: Vec<String>,
    pub notify_room: String,
    pub command_session_minutes: u64,
    pub listen_passphrase: String,
    pub calls_enabled: bool,
    pub turn: bool,
    pub stun_fallback: Vec<String>,
    pub call_answer_timeout_secs: u64,
    pub call_connect_timeout_secs: u64,
    pub call_no_media_secs: u64,
    pub call_max_minutes: u64,
    pub call_mute_alarms: bool,
    pub listen_in_enabled: bool,
    pub listen_max_minutes: u64,
}

impl Default for MatrixConfig {
    fn default() -> Self {
        Self {
            homeserver: String::new(),
            user_id: String::new(),
            owner: String::new(),
            allowed_senders: Vec::new(),
            allowed_rooms: Vec::new(),
            notify_room: String::new(),
            command_session_minutes: 10,
            listen_passphrase: "listen mode".into(),
            calls_enabled: true,
            turn: true,
            stun_fallback: Vec::new(),
            call_answer_timeout_secs: 15,
            call_connect_timeout_secs: 30,
            call_no_media_secs: 30,
            call_max_minutes: 60,
            call_mute_alarms: false,
            listen_in_enabled: true,
            listen_max_minutes: 30,
        }
    }
}

fn access_text(a: &Access) -> String {
    match a {
        Access::Granted => "OK.".into(),
        Access::NeedPassword => "This command needs the command password: send /<command> <password>, or /auth <password> first.".into(),
        Access::Disabled => "Sensitive commands are switched off (no command password is configured on the device).".into(),
        Access::LockedOut { retry_secs } => format!("Too many wrong attempts. Locked for {} more minutes.", retry_secs.div_ceil(60)),
        Access::WrongPassword { attempts_left } => format!("Wrong password. {attempts_left} attempts left."),
    }
}

/// Status for the web panel.
pub fn status_json() -> Value {
    match HANDLE.get() {
        Some(m) => m.status_json(),
        None => {
            json!({"configured": false, "connected": false, "note": "Set [matrix] homeserver, owner and the secret MATRIX_ACCESS_TOKEN"})
        }
    }
}

/// Tell the owner something (watchdog, alerts). Does nothing when Matrix is not set up or no room is known.
pub fn send_owner(text: &str) {
    let Some(m) = HANDLE.get().cloned() else {
        return;
    };
    let Some(room) = m.notify_room() else { return };
    if m.shared.lock().unwrap().encrypted_rooms.contains(&room) {
        return;
    }
    let text = text.to_owned();
    tokio::spawn(async move { m.reply(&room, &text).await });
}

/// The real media stack and brain, when built with the feature `calls`.
#[cfg(feature = "calls")]
fn device_call_deps(st: &Arc<ServiceState>, cfg: &MatrixConfig) -> Option<CallDeps> {
    let vcfg: crate::voice::VoiceConfig = st.config.section("voice");
    let st2 = st.clone();
    Some(CallDeps {
        media: Arc::new(crate::services::matrix_call::Str0mFactory),
        brain: Box::new(move || Arc::new(DeviceBrain::new(st2.clone())) as Arc<dyn CallBrain>),
        limits: CallLimits::from_config(cfg),
        host_ips: None,
        vad_threshold: vcfg.vad_threshold,
    })
}

#[cfg(not(feature = "calls"))]
fn device_call_deps(_st: &Arc<ServiceState>, _cfg: &MatrixConfig) -> Option<CallDeps> {
    None
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let later = Arc::new(LaterQueue::new_in(&st.data_dir));
    let _ = LATER.set(later.clone());
    let cfg: MatrixConfig = st.config.section("matrix");
    let Some(token) = st
        .config
        .secret("MATRIX_ACCESS_TOKEN")
        .filter(|t| !t.trim().is_empty())
    else {
        tracing::info!("matrix: disabled (MATRIX_ACCESS_TOKEN not set)");
        return;
    };
    let Some(base) = clean_homeserver(&cfg.homeserver) else {
        tracing::info!("matrix: disabled ([matrix] homeserver must be an https:// address)");
        return;
    };
    if cfg.owner.trim().is_empty() && cfg.allowed_senders.is_empty() {
        tracing::info!("matrix: disabled ([matrix] owner is not set, nobody would be obeyed)");
        return;
    }
    let hash = st.config.secret("MATRIX_CMD_PASSWORD_HASH").and_then(|h| {
        let parsed = parse_stored_hash(&h);
        if parsed.is_none() {
            tracing::warn!("matrix: MATRIX_CMD_PASSWORD_HASH is not an Argon2 or sha256: hash; sensitive commands stay off");
        }
        parsed
    });
    if hash.is_none() {
        tracing::info!("matrix: no command password hash; /hotspot, /backup, /pc-on and /pc-restart are disabled");
    }
    let host: Arc<dyn Host> = Arc::new(DeviceHost { st: st.clone() });
    let calls = device_call_deps(&st, &cfg);
    let calls_note = if calls.is_some() && cfg.calls_enabled {
        "voice calls from the owner are answered"
    } else {
        "voice calls are rejected"
    };
    let m = Arc::new(Matrix::new(
        cfg,
        token,
        hash,
        host,
        later,
        st.bus.clone(),
        &st.data_dir.join("state"),
        base,
        calls,
    ));
    if HANDLE.set(m.clone()).is_err() {
        return;
    }
    tracing::info!("matrix: enabled (unencrypted rooms only, {calls_note})");
    rt.spawn(async move { m.run().await });
}

#[cfg(test)]
mod tests;
