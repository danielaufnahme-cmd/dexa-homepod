//! The Matrix bot: the `Matrix` handle with its shared state, room notices and the sync loop.

use super::*;

#[derive(Default)]
pub(super) struct Shared {
    pub(super) connected: bool,
    pub(super) last_error: String,
    pub(super) encrypted_rooms: HashSet<String>,
    pub(super) warned_unreadable: HashSet<String>,
    pub(super) last_room: String,
    pub(super) synced_once: bool,
}

/// The call in progress (one at a time): its id and where its signals go.
pub(super) struct ActiveCall {
    pub(super) call_id: String,
    pub(super) tx: tokio::sync::mpsc::UnboundedSender<CallSignal>,
}

pub struct Matrix {
    pub(super) cfg: MatrixConfig,
    pub(super) allow: AllowList,
    pub(super) gate: Arc<Mutex<PasswordGate>>,
    pub(super) api: Api,
    pub(super) host: Arc<dyn Host>,
    pub(super) shared: Mutex<Shared>,
    pub(super) state_file: PathBuf,
    pub(super) later: Arc<LaterQueue>,
    pub(super) bus: Bus,
    /// `None` = calls are not available (built without the feature): invites are declined.
    pub(super) calls: Option<CallDeps>,
    pub(super) active_call: Mutex<Option<ActiveCall>>,
    /// Our `party_id` for version-1 calls.
    pub(super) party_id: String,
    /// The bot's own user id once known (whoami), for `invitee`.
    pub(super) own_id: Mutex<String>,
}

pub(super) static HANDLE: OnceLock<Arc<Matrix>> = OnceLock::new();

pub(super) fn unix_now() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

pub(super) fn trim_reply(s: &str) -> String {
    s.chars().take(MAX_REPLY_CHARS).collect()
}

pub(super) const HELP: &str = "/status  /temps  (open)\n/hotspot on|off  /backup  /pc-on  /pc-restart  (need the command password: /<cmd> <password>, or /auth <password> first)\n/lock  ends your command session\n#later <text>  saves text for the desktop\nAnything else is answered as text.";

impl Matrix {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        cfg: MatrixConfig,
        token: String,
        hash: Option<StoredHash>,
        host: Arc<dyn Host>,
        later: Arc<LaterQueue>,
        bus: Bus,
        state_dir: &Path,
        base: String,
        calls: Option<CallDeps>,
    ) -> Self {
        let state_file = state_dir.join("matrix.json");
        let last_room = std::fs::read_to_string(&state_file)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["last_room"].as_str().map(str::to_owned))
            .unwrap_or_default();
        Self {
            allow: AllowList::from_config(&cfg),
            gate: Arc::new(Mutex::new(PasswordGate::new(
                hash,
                cfg.command_session_minutes,
            ))),
            api: Api::new(base, token),
            host,
            shared: Mutex::new(Shared {
                last_room,
                ..Shared::default()
            }),
            state_file,
            later,
            bus,
            calls,
            active_call: Mutex::new(None),
            party_id: format!(
                "DEXA{:08X}",
                std::collections::hash_map::RandomState::new().hash_one(std::process::id()) as u32
            ),
            own_id: Mutex::new(cfg.user_id.clone()),
            cfg,
        }
    }

    pub(super) fn calls_available(&self) -> bool {
        self.calls.is_some() && self.cfg.calls_enabled
    }

    pub fn status_json(&self) -> Value {
        let s = self.shared.lock().unwrap();
        let mut rooms: Vec<&String> = s.encrypted_rooms.iter().collect();
        rooms.sort();
        json!({
            "configured": true,
            "connected": s.connected,
            "user_id": self.cfg.user_id,
            "owner": self.cfg.owner,
            "commands_enabled": self.gate.lock().unwrap().enabled(),
            "encrypted_rooms": rooms,
            "encrypted_note": "Encrypted rooms are not supported in this version: messages there are not read.",
            "calls": if self.calls_available() {
                "available: the owner can call (unencrypted rooms, legacy 1:1 calls; not Element Call / MatrixRTC)"
            } else if CALLS_SUPPORTED {
                "switched off ([matrix] calls_enabled = false): incoming calls are rejected with a text"
            } else {
                "not available in this build (feature \"calls\"): incoming calls are rejected with a text"
            },
            "in_call": self.active_call.lock().unwrap().is_some(),
            "last_error": s.last_error,
        })
    }

    pub(super) fn notify_room(&self) -> Option<String> {
        if !self.cfg.notify_room.trim().is_empty() {
            return Some(self.cfg.notify_room.trim().to_owned());
        }
        if let Some(r) = self.cfg.allowed_rooms.iter().find(|r| !r.trim().is_empty()) {
            return Some(r.trim().to_owned());
        }
        Some(self.shared.lock().unwrap().last_room.clone()).filter(|r| !r.is_empty())
    }

    pub(super) fn remember_room(&self, room: &str) {
        let mut s = self.shared.lock().unwrap();
        if s.last_room != room {
            s.last_room = room.to_owned();
            if let Some(dir) = self.state_file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&self.state_file, json!({"last_room": room}).to_string());
        }
    }

    pub(super) async fn reply(&self, room: &str, text: &str) {
        if let Err(e) = self.api.send_text(room, text).await {
            tracing::warn!("matrix: could not send a message: {e:#}");
        }
    }

    pub(super) async fn run(self: Arc<Self>) {
        let mut backoff = 1u64;
        let own = loop {
            match self.api.whoami().await {
                Ok(id) => break id,
                Err(e) => {
                    self.set_error(&format!("{e:#}"));
                    tokio::time::sleep(Duration::from_secs(backoff)).await;
                    backoff = (backoff * 2).min(300);
                }
            }
        };
        if !self.cfg.user_id.is_empty() && self.cfg.user_id != own {
            tracing::warn!("matrix: the access token belongs to {own}, not the configured user_id");
        }
        tracing::info!("matrix: signed in as {own}");
        *self.own_id.lock().unwrap() = own.clone();
        let mut since: Option<String> = None;
        let mut backoff = 1u64;
        loop {
            let initial = since.is_none();
            let timeout = if initial { 0 } else { SYNC_TIMEOUT_MS };
            match self.api.sync(since.as_deref(), timeout).await {
                Ok(v) => {
                    backoff = 1;
                    {
                        let mut s = self.shared.lock().unwrap();
                        s.connected = true;
                        s.last_error.clear();
                        s.synced_once = true;
                    }
                    let d = digest_sync(&v, &own);
                    since = d.next_batch.clone().or(since);
                    self.handle_digest(d, initial).await;
                }
                Err(e) => {
                    self.set_error(&format!("{e:#}"));
                    self.shared.lock().unwrap().connected = false;
                    tokio::time::sleep(Duration::from_secs(backoff)).await;
                    backoff = (backoff * 2).min(60);
                }
            }
        }
    }
}

impl Matrix {
    pub(super) fn set_error(&self, e: &str) {
        let mut s = self.shared.lock().unwrap();
        if s.last_error != e {
            tracing::warn!("matrix: {e}");
        }
        s.last_error = e.to_owned();
        s.connected = false;
    }
}
