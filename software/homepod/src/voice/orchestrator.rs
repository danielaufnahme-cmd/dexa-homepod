//! Starts the voice pipeline and runs the loop that turns listener actions into voice turns.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::claude::ConversationHistory;
use super::mic::MicHandle;
use super::sound_guard::SoundGuard;
use super::{claude, mic, tts};
use tokio::sync::mpsc;

use crate::bus::{Bus, Command, Event, VoiceState};
use crate::config::Config;
use crate::tools::ToolCtx;

use super::config::VoiceConfig;
use super::listener::{run_listener_sidecar, VoiceAction};
use super::state::{say, MIC, MIC_MUTED, OFFLINE};
use super::turn::{keep_listening, meeting_ask_turn, run_voice_turn};

/// Spawn the voice pipeline onto `rt`.
pub fn spawn(bus: Bus, config: Arc<Config>, tool_ctx: ToolCtx, rt: &tokio::runtime::Handle) {
    let vcfg: VoiceConfig = config.section("voice");
    let mic = Arc::new(MicHandle::start());
    let _ = MIC.set(mic.clone());
    let muted = Arc::new(AtomicBool::new(false));
    let busy = Arc::new(AtomicBool::new(false));
    let sg_enabled = Arc::new(AtomicBool::new(vcfg.sound_guard));
    let quit = Arc::new(AtomicBool::new(false));

    let (action_tx, action_rx) = mpsc::channel::<VoiceAction>(16);

    // 1. SoundGuard task
    {
        let mut mic_rx = mic.subscribe();
        let bus_sg = bus.clone();
        let enabled = sg_enabled.clone();
        let quit_sg = quit.clone();
        rt.spawn(async move {
            let mut guard = SoundGuard::new();
            let mut was_enabled = false;
            let (mut guard_tick, mut away) = (0u32, false);
            loop {
                if quit_sg.load(Ordering::Relaxed) {
                    break;
                }
                match mic_rx.recv().await {
                    Ok(frame) => {
                        // Always on in Away Mode (#20), else only when switched on.
                        if guard_tick % 100 == 0 {
                            away = crate::services::state()
                                .is_some_and(|st| st.vision.snapshot().away_mode);
                        }
                        guard_tick = guard_tick.wrapping_add(1);
                        if guard_tick % 10 == 0 {
                            crate::services::diag::set_mic_rms(mic::frame_rms(&*frame));
                        }
                        let on = away || enabled.load(Ordering::Relaxed);
                        if on {
                            if !was_enabled {
                                guard.reset();
                            }
                            for det in guard.process_frame(&*frame) {
                                bus_sg.emit(Event::SoundAlert {
                                    kind: det.kind.to_owned(),
                                    confidence: det.confidence,
                                });
                            }
                        }
                        was_enabled = on;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // 2. Wake-word listener sidecar task
    {
        let vcfg_wake = vcfg.clone();
        let mic_wake = mic.clone();
        let muted_wake = muted.clone();
        let busy_wake = busy.clone();
        let quit_wake = quit.clone();
        let action_wake = action_tx.clone();
        rt.spawn(async move {
            run_listener_sidecar(
                &vcfg_wake,
                mic_wake,
                muted_wake,
                busy_wake,
                quit_wake,
                action_wake,
            )
            .await;
        });
    }

    // 3. Bus command watcher task (updates atomics immediately, queues voice actions)
    {
        let mut cmd_rx = bus.subscribe_commands();
        let bus_cmd = bus.clone();
        let muted_cmd = muted.clone();
        let sg_cmd = sg_enabled.clone();
        let quit_cmd = quit.clone();
        let action_cmd = action_tx;
        rt.spawn(async move {
            loop {
                match cmd_rx.recv().await {
                    Ok(Command::Mute(m)) => {
                        muted_cmd.store(m, Ordering::Relaxed);
                        MIC_MUTED.store(m, Ordering::Relaxed);
                        bus_cmd.emit(Event::Muted(m));
                    }
                    Ok(Command::SetSoundGuard(on)) => {
                        sg_cmd.store(on, Ordering::Relaxed);
                    }
                    Ok(Command::StartListening) => {
                        let _ = action_cmd.try_send(VoiceAction::StartListening);
                    }
                    Ok(Command::StartListeningSilent) => {
                        let _ = action_cmd.try_send(VoiceAction::StartListeningSilent);
                    }
                    Ok(Command::AskClaudeVision { path, prompt }) => {
                        let _ = action_cmd.try_send(VoiceAction::AskVision { path, prompt });
                    }
                    Ok(Command::Speak(text)) => {
                        let _ = action_cmd.try_send(VoiceAction::Speak(text));
                    }
                    Ok(Command::PlayChime) => {
                        let _ = action_cmd.try_send(VoiceAction::PlayChime);
                    }
                    Ok(Command::MeetingAskVoice { id }) => {
                        let _ = action_cmd.try_send(VoiceAction::MeetingAsk(id));
                    }
                    Ok(Command::Quit) => {
                        quit_cmd.store(true, Ordering::Relaxed);
                        break;
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // 3b. Remember whether we are offline (#24): the voice turn then runs fully local.
    {
        let mut ev_rx = bus.subscribe();
        rt.spawn(async move {
            loop {
                match ev_rx.recv().await {
                    Ok(Event::Offline(off)) => OFFLINE.store(off, Ordering::Relaxed),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // 4. Serialized voice-turn orchestrator task
    rt.spawn(async move {
        run_orchestrator(
            bus, config, vcfg, tool_ctx, mic, muted, busy, quit, action_rx,
        )
        .await;
    });
}

#[allow(clippy::too_many_arguments)] // each argument is one independent field of the call; a parameter struct would only rename them
async fn run_orchestrator(
    bus: Bus,
    config: Arc<Config>,
    vcfg: VoiceConfig,
    tool_ctx: ToolCtx,
    mic: Arc<MicHandle>,
    muted: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    mut action_rx: mpsc::Receiver<VoiceAction>,
) {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("build reqwest client");
    let mut history = ConversationHistory::default();

    while !quit.load(Ordering::Relaxed) {
        let Some(action) = action_rx.recv().await else {
            break;
        };

        match action {
            VoiceAction::PlayChime => {
                let _ = tokio::task::spawn_blocking(tts::play_chime).await;
            }
            VoiceAction::Speak(text) => {
                busy.store(true, Ordering::Relaxed);
                bus.emit(Event::Answer { text: text.clone() });
                bus.emit(Event::Voice(VoiceState::Speaking));
                bus.send(Command::Duck(true));
                if let Err(e) = say(&http, &config, &vcfg.voice_id, &text).await {
                    tracing::warn!("TTS speak failed: {e}");
                }
                bus.send(Command::Duck(false));
                bus.emit(Event::Voice(VoiceState::Idle));
                busy.store(false, Ordering::Relaxed);
            }
            VoiceAction::WakeWord
            | VoiceAction::StartListening
            | VoiceAction::StartListeningSilent => {
                let wake_during_meeting = matches!(action, VoiceAction::WakeWord)
                    && crate::services::meetings::recording();
                // While a class records (or in School Carry Mode) no voice turn starts, whatever asked for it.
                if muted.load(Ordering::Relaxed)
                    || wake_during_meeting
                    || !crate::services::school::wake_word_allowed()
                {
                    continue;
                }
                let play_chime = !matches!(action, VoiceAction::StartListeningSilent);
                busy.store(true, Ordering::Relaxed);
                run_voice_turn(
                    &http,
                    &bus,
                    &config,
                    &vcfg,
                    &tool_ctx,
                    &mic,
                    &mut history,
                    play_chime,
                )
                .await;
                // A running flashcard quiz keeps listening without the wake word.
                while keep_listening(&bus)
                    && !muted.load(Ordering::Relaxed)
                    && !quit.load(Ordering::Relaxed)
                {
                    run_voice_turn(
                        &http,
                        &bus,
                        &config,
                        &vcfg,
                        &tool_ctx,
                        &mic,
                        &mut history,
                        false,
                    )
                    .await;
                }
                // Drain any wake events queued during this turn (no follow-up without wake word).
                while let Ok(extra) = action_rx.try_recv() {
                    if matches!(extra, VoiceAction::PlayChime) {
                        let _ = tokio::task::spawn_blocking(tts::play_chime).await;
                    }
                }
                busy.store(false, Ordering::Relaxed);
            }
            VoiceAction::MeetingAsk(id) => {
                busy.store(true, Ordering::Relaxed);
                meeting_ask_turn(&http, &bus, &config, &vcfg, &mic, &muted, &id).await;
                busy.store(false, Ordering::Relaxed);
            }
            VoiceAction::AskVision { path, prompt } => {
                busy.store(true, Ordering::Relaxed);
                bus.emit(Event::WakeScreen);
                bus.send(Command::Duck(true));
                bus.emit(Event::Heard {
                    text: prompt.clone(),
                    partial: false,
                });
                bus.emit(Event::Voice(VoiceState::Thinking));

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
                            tracing::warn!("TTS vision sentence error: {e}");
                        }
                    }
                });

                if let Err(e) =
                    claude::ask_vision(&http, &config, &vcfg, &path, &prompt, sentence_tx, &bus)
                        .await
                {
                    tracing::warn!("Claude Vision error: {e}");
                    bus.emit(Event::Voice(VoiceState::Error));
                    let _ = tts_task.await;
                    tokio::time::sleep(Duration::from_millis(800)).await;
                } else {
                    let _ = tts_task.await;
                }
                bus.emit(Event::Voice(VoiceState::Idle));
                bus.send(Command::Duck(false));
                busy.store(false, Ordering::Relaxed);
            }
        }
    }
}
