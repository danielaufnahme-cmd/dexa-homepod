//! Process-wide voice state (offline flag, mic mute, mic handle) and `say`, the one way to speak a line.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::mic::MicHandle;
use super::offline_reply::is_network_error;
use super::{offline, tts};

use crate::config::Config;

/// True while `Event::Offline(true)` is the latest connectivity state.
pub(super) static OFFLINE: AtomicBool = AtomicBool::new(false);

pub fn is_offline() -> bool {
    OFFLINE.load(Ordering::Relaxed)
}

/// The microphone mute (button / `Command::Mute`). A Matrix call's listen-in sends silence while it is on.
pub(super) static MIC_MUTED: AtomicBool = AtomicBool::new(false);

#[cfg_attr(not(feature = "calls"), allow(dead_code))]
pub fn mic_muted() -> bool {
    MIC_MUTED.load(Ordering::Relaxed)
}

/// Speak one piece of text: the cloned ElevenLabs voice when online, the local Piper voice when
/// offline or when the request cannot get out. With neither, a chime so the user hears something.
pub(super) async fn say(
    http: &reqwest::Client,
    config: &Config,
    voice_id: &str,
    text: &str,
) -> anyhow::Result<()> {
    // School mute: the text is on the screen already; no voice is made at all (and no fallback chime).
    if !crate::services::school::audio_allowed() {
        return Ok(());
    }
    if !is_offline() {
        match tts::speak(http, config, voice_id, text).await {
            Ok(()) => return Ok(()),
            Err(e) if is_network_error(&e) => {
                tracing::info!("TTS unreachable, using the offline voice")
            }
            Err(e) => return Err(e),
        }
    }
    let ocfg = offline::OfflineVoiceConfig::load(config);
    if let Err(e) = offline::speak(&ocfg, text).await {
        tracing::info!("offline voice unavailable: {e:#}");
        let _ = tokio::task::spawn_blocking(tts::play_chime).await;
    }
    Ok(())
}

/// The microphone, once the voice pipeline runs (the meeting recorder listens to it too).
pub(super) static MIC: std::sync::OnceLock<Arc<MicHandle>> = std::sync::OnceLock::new();

pub fn mic_handle() -> Option<Arc<MicHandle>> {
    MIC.get().cloned()
}
