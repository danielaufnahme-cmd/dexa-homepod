//! Voice call rules: invite decisions, call event contents and the per-call session state.

use super::*;

/// Built with the media stack (cargo feature `calls`)? Without it every incoming call is rejected with a text.
pub const CALLS_SUPPORTED: bool = cfg!(feature = "calls");

pub const CALL_REJECT_TEXT: &str =
    "Voice calls are not available yet. Please send a text message instead.";
pub const CALL_ENCRYPTED_TEXT: &str =
    "I cannot take calls in an encrypted room: calls there need end-to-end encryption, which I do not support. Please call me from an unencrypted chat.";
pub const CALL_BAD_OFFER_TEXT: &str =
    "I could not read that call (it has no audio offer). Please try again.";

/// The `version` field of a call: 0 (an integer) or "1" (a string, also used for anything newer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CallVersion {
    #[default]
    V0,
    V1,
}

impl CallVersion {
    pub fn parse(v: &Value) -> Self {
        match v {
            Value::Null => CallVersion::V0,
            Value::Number(n) if n.as_u64() == Some(0) => CallVersion::V0,
            Value::String(s) if s.trim() == "0" => CallVersion::V0,
            _ => CallVersion::V1,
        }
    }

    pub fn json(self) -> Value {
        match self {
            CallVersion::V0 => json!(0),
            CallVersion::V1 => json!("1"),
        }
    }
}

/// What to do with an incoming `m.call.invite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteDecision {
    /// No answer at all (not for us, a stranger, expired, a repeat).
    Ignore(&'static str),
    /// Decline with this text in the room.
    Decline(&'static str),
    /// Already in another call: hang up with `user_busy`.
    Busy,
    Accept,
}

/// The invite rules, pure: owner only (the command allow-list), unencrypted rooms only, one call at a time.
pub fn decide_invite(
    inv: &CallInvite,
    allow: &AllowList,
    own: &str,
    room_encrypted: bool,
    calls_available: bool,
    active_call: Option<&str>,
) -> InviteDecision {
    if !allow.obeys(&inv.sender, &inv.room) {
        return InviteDecision::Ignore("sender or room not allowed");
    }
    if inv
        .invitee
        .as_deref()
        .is_some_and(|i| !own.is_empty() && i != own)
    {
        return InviteDecision::Ignore("the call is for someone else");
    }
    if inv.lifetime_ms > 0 && inv.age_ms >= inv.lifetime_ms {
        return InviteDecision::Ignore("the invite has expired");
    }
    match active_call {
        Some(id) if id == inv.call_id => {
            return InviteDecision::Ignore("already handling this call")
        }
        Some(_) => return InviteDecision::Busy,
        None => {}
    }
    if !calls_available {
        return InviteDecision::Decline(CALL_REJECT_TEXT);
    }
    if room_encrypted {
        return InviteDecision::Decline(CALL_ENCRYPTED_TEXT);
    }
    if !inv.offer_sdp.contains("m=audio") {
        return InviteDecision::Decline(CALL_BAD_OFFER_TEXT);
    }
    InviteDecision::Accept
}

/// Content of a call event of ours: `call_id`, `version` like the invite, `party_id` for version 1.
pub fn call_content(call: &CallInvite, party_id: &str, mut extra: Value) -> Value {
    extra["call_id"] = json!(call.call_id);
    extra["version"] = call.version.json();
    if call.version == CallVersion::V1 {
        extra["party_id"] = json!(party_id);
    }
    extra
}

pub fn answer_content(call: &CallInvite, party_id: &str, sdp: &str) -> Value {
    call_content(
        call,
        party_id,
        json!({"answer": {"type": "answer", "sdp": sdp}}),
    )
}

/// Trickle ICE. An empty candidate string marks the end of our candidates (version 1).
pub fn candidates_content(
    call: &CallInvite,
    party_id: &str,
    sdp_mid: &str,
    candidates: &[String],
) -> Value {
    let list: Vec<Value> = candidates
        .iter()
        .map(|c| json!({"candidate": c, "sdpMid": sdp_mid, "sdpMLineIndex": 0}))
        .collect();
    call_content(call, party_id, json!({"candidates": list}))
}

pub fn hangup_content(call: &CallInvite, party_id: &str, reason: &str) -> Value {
    call_content(call, party_id, json!({"reason": reason}))
}

/// Decline before answering: `m.call.reject` in version 1, a hangup in version 0.
pub fn decline_event(call: &CallInvite, party_id: &str) -> (&'static str, Value) {
    match call.version {
        CallVersion::V1 => ("m.call.reject", call_content(call, party_id, json!({}))),
        CallVersion::V0 => ("m.call.hangup", call_content(call, party_id, json!({}))),
    }
}

/// The `a=mid:` of the first audio m-line of an SDP ("0" when it has none).
pub fn audio_mid(sdp: &str) -> String {
    let mut in_audio = false;
    for line in sdp.lines().map(str::trim) {
        if line.starts_with("m=") {
            in_audio = line.starts_with("m=audio");
        } else if in_audio {
            if let Some(mid) = line.strip_prefix("a=mid:") {
                return mid.trim().to_owned();
            }
        }
    }
    "0".into()
}

/// Host and port of every server in `uris` that answers STUN binding requests: `stun:` and UDP `turn:`
/// (a TURN server is a STUN server too). TLS and TCP-only entries are skipped. No credentials are kept.
pub fn stun_targets(uris: &[String]) -> Vec<(String, u16)> {
    let mut out: Vec<(String, u16)> = Vec::new();
    for uri in uris {
        let uri = uri.trim();
        let (rest, query) = uri.split_once('?').unwrap_or((uri, ""));
        let Some((scheme, hostport)) = rest.split_once(':') else {
            continue;
        };
        if !matches!(scheme.to_ascii_lowercase().as_str(), "stun" | "turn") {
            continue;
        }
        if query
            .split('&')
            .any(|kv| kv.eq_ignore_ascii_case("transport=tcp"))
        {
            continue;
        }
        let hostport = hostport.trim_start_matches("//");
        let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
            let Some((h, tail)) = v6.split_once(']') else {
                continue;
            };
            (
                h.to_owned(),
                tail.strip_prefix(':')
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(3478),
            )
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) => match p.parse() {
                    Ok(p) => (h.to_owned(), p),
                    Err(_) => continue,
                },
                None => (hostport.to_owned(), 3478),
            }
        };
        if host.is_empty() || host.contains(['/', '@', ' ']) {
            continue;
        }
        if !out.iter().any(|(h, p)| *h == host && *p == port) {
            out.push((host, port));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    Idle,
    Ringing,
    /// Talking: the room speaker is muted, speech goes to the call only.
    Active,
    /// Silent listen-in: all speech is ignored except the passphrase.
    ListenIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtsRoute {
    Room,
    CallOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechAction {
    /// Speech to be handled normally (as part of the call).
    Process,
    /// Not heard on purpose (during listen-in).
    Ignore,
    /// The passphrase was said: listen-in switched.
    ListenInChanged(bool),
}

/// The rules of a call:
/// * the room speaker is muted for the whole session (`speaker_muted`) and TTS goes only to the call
/// * the passphrase starts a silent listen-in; during it everything is ignored except that exact phrase
/// * every listen-in change (also the call ending during one, or the time cap) says so through
///   `listen_in_event`; the LED and screen badge hang on that and there is deliberately no setting to switch it off
/// * `[matrix] listen_in_enabled = false` switches listen-in off completely (the passphrase is then just speech)
#[derive(Debug, Clone)]
pub struct CallSession {
    phase: CallPhase,
    passphrase: String,
    listen_enabled: bool,
    listen_since: Option<std::time::Instant>,
    /// Set by every method that changes the listen-in state; take it with `listen_in_event`.
    pending_event: Option<bool>,
}

pub(super) fn normalize_phrase(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl CallSession {
    #[allow(dead_code)]
    pub fn new(passphrase: &str) -> Self {
        Self::with_listen_in(passphrase, true)
    }

    pub fn with_listen_in(passphrase: &str, listen_enabled: bool) -> Self {
        let p = normalize_phrase(passphrase);
        Self {
            phase: CallPhase::Idle,
            passphrase: if p.is_empty() {
                "listen mode".into()
            } else {
                p
            },
            listen_enabled,
            listen_since: None,
            pending_event: None,
        }
    }

    #[allow(dead_code)] // used by tests and the web status to come
    pub fn phase(&self) -> CallPhase {
        self.phase
    }

    pub fn ring(&mut self) {
        if self.phase == CallPhase::Idle {
            self.phase = CallPhase::Ringing;
        }
    }

    pub fn accept(&mut self) {
        if self.phase == CallPhase::Ringing {
            self.phase = CallPhase::Active;
        }
    }

    pub fn end(&mut self) {
        if self.phase == CallPhase::ListenIn {
            self.pending_event = Some(false);
        }
        self.listen_since = None;
        self.phase = CallPhase::Idle;
    }

    /// The room speaker stays silent from the moment the call is accepted until it ends.
    pub fn speaker_muted(&self) -> bool {
        matches!(self.phase, CallPhase::Active | CallPhase::ListenIn)
    }

    pub fn tts_route(&self) -> TtsRoute {
        if self.speaker_muted() {
            TtsRoute::CallOnly
        } else {
            TtsRoute::Room
        }
    }

    pub fn listening_in(&self) -> bool {
        self.phase == CallPhase::ListenIn
    }

    /// The caller said something (a finished transcript).
    pub fn on_speech(&mut self, text: &str) -> SpeechAction {
        let said = normalize_phrase(text) == self.passphrase;
        match (self.phase, said) {
            (CallPhase::Active, true) if self.listen_enabled => {
                self.phase = CallPhase::ListenIn;
                self.listen_since = Some(std::time::Instant::now());
                self.pending_event = Some(true);
                SpeechAction::ListenInChanged(true)
            }
            (CallPhase::ListenIn, true) => {
                self.stop_listen_in();
                SpeechAction::ListenInChanged(false)
            }
            (CallPhase::ListenIn, false) => SpeechAction::Ignore,
            _ => SpeechAction::Process,
        }
    }

    fn stop_listen_in(&mut self) {
        self.phase = CallPhase::Active;
        self.listen_since = None;
        self.pending_event = Some(false);
    }

    /// The hard cap: listen-in that has run for `cap` by `now` ends (true = it just ended).
    pub fn enforce_listen_cap(&mut self, now: std::time::Instant, cap: Duration) -> bool {
        match self.listen_since {
            Some(since)
                if self.phase == CallPhase::ListenIn
                    && now.saturating_duration_since(since) >= cap =>
            {
                self.stop_listen_in();
                true
            }
            _ => false,
        }
    }

    /// `Some(on)` once after every listen-in change. Always produced; there is no switch to turn it off.
    pub fn listen_in_event(&mut self) -> Option<bool> {
        self.pending_event.take()
    }

    /// Send the pending indicator change to the bus (LED and screen badge).
    pub fn emit_indicator(&mut self, bus: &Bus) {
        if let Some(on) = self.listen_in_event() {
            bus.emit(Event::ListenIn(on));
        }
    }
}
