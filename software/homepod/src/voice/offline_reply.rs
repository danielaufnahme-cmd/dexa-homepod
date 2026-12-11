//! Offline fallback: detects network errors and answers with the local model.

use crate::bus::{Bus, Event, VoiceState};
use crate::config::Config;

use super::config::VoiceConfig;
use super::state::say;
use super::tts;

/// The cloud cannot be reached: answer with the local llama.cpp model when one is selected and downloaded.
/// The reply goes out as `Event::OfflineAnswer` (and as an `Answer` that starts with "Offline answer: "). No tools. True = answered.
pub(super) async fn offline_ai_reply(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    bus: &Bus,
    heard: &str,
) -> bool {
    let Some(ai) = crate::services::offline_ai::global() else {
        return false;
    };
    if !crate::services::offline_ai::use_offline_ai(ai.mode(), ai.downloaded(ai.mode()), true) {
        return false;
    }
    bus.emit(Event::Voice(VoiceState::Thinking));
    match ai.ask(heard).await {
        Ok(text) => {
            bus.emit(Event::OfflineAnswer {
                text: text.clone(),
                model: ai.model_name(),
            });
            bus.emit(Event::Answer {
                text: format!("Offline answer: {text}"),
            });
            bus.emit(Event::Voice(VoiceState::Speaking));
            if let Err(e) = say(http, config, &vcfg.voice_id, &text).await {
                tracing::warn!("offline answer TTS failed: {e}");
            }
            true
        }
        Err(e) => {
            tracing::info!("offline AI could not answer: {e:#}");
            false
        }
    }
}

pub(super) async fn emit_offline_notice(bus: &Bus) {
    bus.emit(Event::Offline(true));
    bus.emit(Event::Toast(
        "Offline — timers & local controls still work".into(),
    ));
    let _ = tokio::task::spawn_blocking(tts::play_chime).await;
}

pub(crate) fn is_network_error(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(req_err) = cause.downcast_ref::<reqwest::Error>() {
            if req_err.is_connect()
                || req_err.is_timeout()
                || req_err.is_request()
                || req_err.is_body()
            {
                return true;
            }
        }
        if let Some(io_err) = cause.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind;
            if matches!(
                io_err.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::NotConnected
                    | ErrorKind::TimedOut
                    | ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
            ) {
                return true;
            }
        }
    }
    let msg = format!("{err:#}").to_lowercase();
    msg.contains("dns error")
        || msg.contains("failed to lookup")
        || msg.contains("connection refused")
        || msg.contains("network is unreachable")
        || msg.contains("timed out")
        || msg.contains("error sending request")
}
