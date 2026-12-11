//! One voice turn: record, transcribe, ask Claude (or the offline model), speak, and follow-up listening.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::claude::ConversationHistory;
use super::mic::MicHandle;
use super::offline_reply::is_network_error;
use super::{claude, fast_path, mic, offline, stt, tts};
use tokio::sync::mpsc;

use crate::bus::{Bus, Command, Event, VoiceState};
use crate::config::Config;
use crate::tools::ToolCtx;

use super::config::VoiceConfig;
use super::offline_reply::{emit_offline_notice, offline_ai_reply};
use super::state::{is_offline, say, OFFLINE};

#[allow(clippy::too_many_arguments)] // each argument is one independent field of the call; a parameter struct would only rename them
pub(super) async fn run_voice_turn(
    http: &reqwest::Client,
    bus: &Bus,
    config: &Config,
    vcfg: &VoiceConfig,
    tool_ctx: &ToolCtx,
    mic: &MicHandle,
    history: &mut ConversationHistory,
    play_chime: bool,
) {
    QUIET_TURNS.fetch_add(1, Ordering::Relaxed);
    bus.emit(Event::WakeScreen);
    bus.send(Command::Duck(true));
    if play_chime {
        let _ = tokio::task::spawn_blocking(tts::play_chime).await;
    }

    bus.emit(Event::Voice(VoiceState::Listening));
    let pcm = mic::record_utterance(mic.subscribe(), vcfg.vad_threshold).await;
    if pcm.len() < mic::FRAME_SAMPLES * 20 {
        // Too short / no speech onset.
        bus.emit(Event::Voice(VoiceState::Idle));
        bus.send(Command::Duck(false));
        return;
    }

    bus.emit(Event::Voice(VoiceState::Thinking));
    let ocfg = offline::OfflineVoiceConfig::load(config);
    let online_stt = if is_offline() {
        None
    } else {
        Some(stt::transcribe(http, config, &pcm).await)
    };
    let heard = match online_stt {
        Some(Ok(t)) => {
            bus.emit(Event::Offline(false));
            t
        }
        // Offline (or the request cannot get out): Vosk on the device (#24).
        other => {
            let net_down = match &other {
                None => true,
                Some(Err(e)) => is_network_error(e),
                Some(Ok(_)) => false,
            };
            if let Some(Err(e)) = &other {
                tracing::warn!("STT error: {e}");
            }
            let local = if net_down {
                offline::transcribe(&ocfg, &pcm).await
            } else {
                Err(anyhow::anyhow!("not offline"))
            };
            match local {
                Ok(t) => {
                    OFFLINE.store(true, Ordering::Relaxed);
                    bus.emit(Event::Offline(true));
                    t
                }
                Err(e) => {
                    if net_down {
                        tracing::info!("offline speech-to-text unavailable: {e:#}");
                        if !is_offline() {
                            emit_offline_notice(bus).await;
                        }
                    }
                    bus.emit(Event::Voice(VoiceState::Error));
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    bus.emit(Event::Voice(VoiceState::Idle));
                    bus.send(Command::Duck(false));
                    return;
                }
            }
        }
    };

    if heard.trim().is_empty() {
        bus.emit(Event::Voice(VoiceState::Idle));
        bus.send(Command::Duck(false));
        return;
    }
    bus.emit(Event::Heard {
        text: heard.clone(),
        partial: false,
    });
    QUIET_TURNS.store(0, Ordering::Relaxed);

    // Local fast-path (#11): handle basic playback/volume/favorite/mute/time locally (<5 ms, €0 API).
    match fast_path::try_handle(&heard, bus) {
        fast_path::FastPathOutcome::HandledSilent => {
            bus.emit(Event::Voice(VoiceState::Idle));
            bus.send(Command::Duck(false));
            return;
        }
        fast_path::FastPathOutcome::HandledSpeak(reply) => {
            bus.emit(Event::Answer {
                text: reply.clone(),
            });
            bus.emit(Event::Voice(VoiceState::Speaking));
            if let Err(e) = say(http, config, &vcfg.voice_id, &reply).await {
                tracing::warn!("TTS fast-path speak failed: {e}");
            }
            bus.emit(Event::Voice(VoiceState::Idle));
            bus.send(Command::Duck(false));
            return;
        }
        fast_path::FastPathOutcome::PassToClaude => {}
    }

    // Offline (#24): timers, alarms, volume, clock/date and cached music, with no internet.
    if is_offline() {
        let st = crate::services::state_or_init(tool_ctx);
        let intent = offline::parse_intent(&heard);
        // Nothing the local command parser knows: ask the local model, if one is set up (no tools).
        if intent == offline::OfflineIntent::Unknown
            && offline_ai_reply(http, config, vcfg, bus, &heard).await
        {
            bus.emit(Event::Voice(VoiceState::Idle));
            bus.send(Command::Duck(false));
            return;
        }
        let reply = offline::execute(intent, &st, bus).await;
        bus.emit(Event::Answer {
            text: reply.clone(),
        });
        bus.emit(Event::Voice(VoiceState::Speaking));
        let _ = say(http, config, &vcfg.voice_id, &reply).await;
        bus.emit(Event::Voice(VoiceState::Idle));
        bus.send(Command::Duck(false));
        return;
    }

    let (sentence_tx, mut sentence_rx) = mpsc::channel::<String>(32);
    let http_tts = http.clone();
    let cfg_tts = config.clone();
    let voice_id = vcfg.voice_id.clone();
    let bus_tts = bus.clone();

    let tts_task = tokio::spawn(async move {
        let mut started_speaking = false;
        while let Some(sentence) = sentence_rx.recv().await {
            if !started_speaking {
                started_speaking = true;
                bus_tts.emit(Event::Voice(VoiceState::Speaking));
            }
            if let Err(e) = say(&http_tts, &cfg_tts, &voice_id, &sentence).await {
                tracing::warn!("TTS stream sentence error: {e}");
            }
        }
    });

    if let Err(e) = claude::ask_with_tools(
        http,
        config,
        vcfg,
        tool_ctx,
        history,
        &heard,
        sentence_tx,
        bus,
    )
    .await
    {
        tracing::warn!("Claude error: {e}");
        if is_network_error(&e) {
            emit_offline_notice(bus).await;
            // The cloud is unreachable: the local model answers, marked as an offline answer.
            if offline_ai_reply(http, config, vcfg, bus, &heard).await {
                let _ = tts_task.await;
                bus.emit(Event::Voice(VoiceState::Idle));
                bus.send(Command::Duck(false));
                return;
            }
        }
        bus.emit(Event::Voice(VoiceState::Error));
        let _ = tts_task.await;
        tokio::time::sleep(Duration::from_millis(800)).await;
        bus.emit(Event::Voice(VoiceState::Idle));
        bus.send(Command::Duck(false));
        return;
    }

    bus.emit(Event::Offline(false));
    let _ = tts_task.await;
    bus.emit(Event::Voice(VoiceState::Idle));
    bus.send(Command::Duck(false));
}

/// One spoken question about meeting `id` (its "Ask" tab): listen until the speaker pauses, transcribe, answer
/// from that meeting (`meetings::ask::answer`), show and speak the answer. The steps go out as
/// `Event::MeetingQa` (the tab shows them; the voice banner stays away).
pub(super) async fn meeting_ask_turn(
    http: &reqwest::Client,
    bus: &Bus,
    config: &Config,
    vcfg: &VoiceConfig,
    mic: &MicHandle,
    muted: &AtomicBool,
    id: &str,
) {
    let emit = |question: &str, answer: &str, state: &str| {
        bus.emit(Event::MeetingQa {
            id: id.to_owned(),
            question: question.to_owned(),
            answer: answer.to_owned(),
            state: state.to_owned(),
            spoken: true,
        })
    };
    if !crate::services::lock::allowed(crate::services::lock::Area::Meetings) {
        emit("", "Locked: use Face ID or your PIN", "error");
        return;
    }
    if muted.load(Ordering::Relaxed) || crate::services::meetings::recording() {
        emit(
            "",
            if muted.load(Ordering::Relaxed) {
                "The microphone is muted"
            } else {
                "A meeting is being recorded"
            },
            "error",
        );
        return;
    }
    bus.send(Command::Duck(true));
    let _ = tokio::task::spawn_blocking(tts::play_chime).await;
    emit("", "", "listening");
    let pcm = mic::record_utterance(mic.subscribe(), vcfg.vad_threshold).await;
    if pcm.len() < mic::FRAME_SAMPLES * 20 {
        emit("", "", "idle");
        bus.send(Command::Duck(false));
        return;
    }
    emit("", "", "thinking");
    let heard = transcribe_any(http, config, &pcm).await;
    let question = match heard {
        Ok(t) if !t.trim().is_empty() => t.trim().to_owned(),
        Ok(_) => {
            emit("", "", "idle");
            bus.send(Command::Duck(false));
            return;
        }
        Err(e) => {
            tracing::warn!("meeting ask: speech-to-text failed: {e:#}");
            emit("", "I could not understand that", "error");
            bus.send(Command::Duck(false));
            return;
        }
    };
    emit(&question, "", "thinking");
    let Some(st) = crate::services::state() else {
        emit(&question, "Not ready yet", "error");
        bus.send(Command::Duck(false));
        return;
    };
    match crate::services::meetings::ask::answer(&st, http, id, &question).await {
        Ok(answer) => {
            emit(&question, &answer, "answered");
            let spoken = answer.strip_prefix("Offline answer: ").unwrap_or(&answer);
            if let Err(e) = say(http, config, &vcfg.voice_id, spoken).await {
                tracing::warn!("meeting ask: speaking the answer failed: {e}");
            }
        }
        Err(e) => emit(
            &question,
            &crate::services::meetings::ask::short_error(&e),
            "error",
        ),
    }
    bus.send(Command::Duck(false));
}

/// Speech to text with the cloud service, or on the device (Vosk) when offline or the cloud is unreachable.
async fn transcribe_any(
    http: &reqwest::Client,
    config: &Config,
    pcm: &[i16],
) -> anyhow::Result<String> {
    if !is_offline() {
        match stt::transcribe(http, config, pcm).await {
            Ok(t) => return Ok(t),
            Err(e) if is_network_error(&e) => {}
            Err(e) => return Err(e),
        }
    }
    offline::transcribe(&offline::OfflineVoiceConfig::load(config), pcm).await
}

/// Voice turns in a row in which nothing was understood (silence, errors).
static QUIET_TURNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// After a turn: listen again right away? True while a flashcard quiz (#U10) runs and the learner keeps
/// talking; two silent turns pause it.
pub(super) fn keep_listening(_bus: &Bus) -> bool {
    let Some(st) = crate::services::state() else {
        return false;
    };
    let quiet = QUIET_TURNS.load(Ordering::Relaxed);
    st.study.is_active() && !is_offline() && quiet < 2
}
