//! The call gate: while a call is active, local speech and chimes are held silent (alarms may still ring).

use std::sync::atomic::{AtomicBool, Ordering};

/// What a local playback is, for the call speaker gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSound {
    /// TTS, offline voice, intercom messages, test sounds.
    Speech,
    /// The listening chime.
    Chime,
    /// Alarm / timer ringing tone (safety-relevant).
    Alarm,
}

/// A Matrix voice call holds the room speaker silent (`CallSession::speaker_muted`).
static CALL_SPEAKER_MUTE: AtomicBool = AtomicBool::new(false);
/// `[matrix] call_mute_alarms`: alarms are silenced too during a call (default: they still ring).
static CALL_MUTE_ALARMS: AtomicBool = AtomicBool::new(false);

pub(super) static BLOCKED_PLAYBACKS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Set by the call runner on every call phase change (and cleared when the call ends, also on errors).
pub fn set_call_speaker_mute(muted: bool, mute_alarms: bool) {
    CALL_MUTE_ALARMS.store(mute_alarms, Ordering::SeqCst);
    CALL_SPEAKER_MUTE.store(muted, Ordering::SeqCst);
}

/// May this sound reach the local speaker right now?
pub fn local_output_allowed(kind: LocalSound) -> bool {
    // School mode, a class recording, School Carry Mode: nothing at all, alarms included.
    if !crate::services::school::audio_allowed() {
        return false;
    }
    if !CALL_SPEAKER_MUTE.load(Ordering::SeqCst) {
        return true;
    }
    kind == LocalSound::Alarm && !CALL_MUTE_ALARMS.load(Ordering::SeqCst)
}

/// How many local playbacks the call gate has refused (diagnostics and tests).
#[allow(dead_code)] // diagnostics and tests
pub fn blocked_playbacks() -> u64 {
    BLOCKED_PLAYBACKS.load(Ordering::SeqCst)
}

/// Tests that flip the global call speaker gate hold this, so no other test sees the gate open by surprise.
#[cfg(test)]
pub(crate) static CALL_GATE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
