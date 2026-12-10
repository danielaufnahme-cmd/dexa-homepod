//! Voice pipeline orchestrator: mic capture, wake-word listener sidecar, sound guard,
//! ElevenLabs Scribe STT, Anthropic Claude streaming + tools, and ElevenLabs Flash TTS.

pub mod claude;
pub mod fast_path;
pub mod mic;
pub mod offline;
pub mod sound_guard;
pub mod stt;
pub mod tts;
pub mod tutor;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::mpsc;

use crate::bus::{Bus, Command, Event, VoiceState};
use crate::config::Config;
use crate::tools::ToolCtx;

use self::claude::ConversationHistory;
use self::mic::MicHandle;
use self::sound_guard::SoundGuard;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub listener_python: String,
    pub listener_script: String,
    pub wake_model: String,
    pub claude_model: String,
    pub calendar_model: String,
    pub voice_id: String,
    pub sound_guard: bool,
    pub vad_threshold: f32,
}

impl VoiceConfig {
    pub const fn default_claude_model() -> &'static str {
        "claude-sonnet-5-5"
    }
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            listener_python: "python3".into(),
            listener_script: String::new(),
            wake_model: String::new(),
            claude_model: Self::default_claude_model().into(),
            calendar_model: Self::default_claude_model().into(),
            voice_id: String::new(),
            sound_guard: false,
            vad_threshold: 450.0,
        }
    }
}

/// True while `Event::Offline(true)` is the latest connectivity state.
static OFFLINE: AtomicBool = AtomicBool::new(false);

pub fn is_offline() -> bool {
    OFFLINE.load(Ordering::Relaxed)
}

/// The microphone mute (button / `Command::Mute`). A Matrix call's listen-in sends silence while it is on.
static MIC_MUTED: AtomicBool = AtomicBool::new(false);

#[cfg_attr(not(feature = "calls"), allow(dead_code))]
pub fn mic_muted() -> bool {
    MIC_MUTED.load(Ordering::Relaxed)
}

/// Speak one piece of text: the cloned ElevenLabs voice when online, the local Piper voice when
/// offline or when the request cannot get out. With neither, a chime so the user hears something.
async fn say(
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

enum VoiceAction {
    WakeWord,
    StartListening,
    StartListeningSilent,
    AskVision { path: String, prompt: String },
    Speak(String),
    PlayChime,
}

#[derive(Deserialize)]
struct ListenerLine {
    event: String,
    #[serde(default)]
    word: String,
    #[serde(default)]
    score: f32,
    #[serde(default)]
    threshold: f32,
}

fn resolve_listener_script(configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        let p = PathBuf::from(configured.trim());
        return p.is_file().then_some(p);
    }
    let mut candidates = vec![
        PathBuf::from("listener/listener.py"),
        PathBuf::from("software/listener/listener.py"),
        PathBuf::from("../listener/listener.py"),
        PathBuf::from("/opt/homepot/listener/listener.py"),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("listener/listener.py"));
            candidates.push(dir.join("../listener/listener.py"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn resolve_wake_model(configured: &str) -> Option<PathBuf> {
    let p = if !configured.trim().is_empty() {
        PathBuf::from(configured.trim())
    } else {
        dirs::home_dir()
            .unwrap_or_default()
            .join(".local/share/dexa/models/wake/dexa.tflite")
    };
    p.is_file().then_some(p)
}

/// The microphone, once the voice pipeline runs (the meeting recorder listens to it too).
static MIC: std::sync::OnceLock<Arc<MicHandle>> = std::sync::OnceLock::new();

pub fn mic_handle() -> Option<Arc<MicHandle>> {
    MIC.get().cloned()
}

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

async fn run_listener_sidecar(
    vcfg: &VoiceConfig,
    mic: Arc<MicHandle>,
    muted: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    action_tx: mpsc::Sender<VoiceAction>,
) {
    let Some(script) = resolve_listener_script(&vcfg.listener_script) else {
        tracing::warn!("wake listener script not found; wake-word detection disabled");
        return;
    };
    let Some(model) = resolve_wake_model(&vcfg.wake_model) else {
        tracing::warn!("wake model not found; wake-word detection disabled");
        return;
    };

    while !quit.load(Ordering::Relaxed) {
        // A class recording or School Carry Mode: the listener is not running at all (no CPU, no wake word).
        if !crate::services::school::wake_word_allowed() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let mut child = match TokioCommand::new(&vcfg.listener_python)
            .arg(&script)
            .arg("--model")
            .arg(&model)
            .arg("--reset-on-wake")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(
                    "failed to spawn wake listener ({}): {e}",
                    vcfg.listener_python
                );
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

        let Some(mut stdin) = child.stdin.take() else {
            break;
        };
        let Some(stdout) = child.stdout.take() else {
            break;
        };

        let quit_pipe = quit.clone();
        let muted_pipe = muted.clone();
        let busy_pipe = busy.clone();
        let mut mic_rx = mic.subscribe();

        let pipe_task = tokio::spawn(async move {
            let mut pcm_bytes = [0_u8; mic::FRAME_SAMPLES * 2];
            while !quit_pipe.load(Ordering::Relaxed) {
                match mic_rx.recv().await {
                    Ok(frame) => {
                        // No wake word while a meeting is recorded: "Dexa" said in conversation must not interrupt.
                        if muted_pipe.load(Ordering::Relaxed)
                            || busy_pipe.load(Ordering::Relaxed)
                            || crate::services::meetings::recording()
                            || !crate::services::school::wake_word_allowed()
                        {
                            continue;
                        }
                        for (i, &s) in frame.iter().enumerate() {
                            let le = s.to_le_bytes();
                            pcm_bytes[i * 2] = le[0];
                            pcm_bytes[i * 2 + 1] = le[1];
                        }
                        if stdin.write_all(&pcm_bytes).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let mut lines = BufReader::new(stdout).lines();
        let mut paused = false;
        while !quit.load(Ordering::Relaxed) {
            let next = tokio::select! {
                l = lines.next_line() => l,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    if crate::services::school::wake_word_allowed() { continue; }
                    paused = true;
                    break;
                }
            };
            match next {
                Ok(Some(line)) => {
                    if let Ok(msg) = serde_json::from_str::<ListenerLine>(&line) {
                        match msg.event.as_str() {
                            "ready" => tracing::info!(
                                "wake listener ready (word={}, threshold={:.3})",
                                msg.word,
                                msg.threshold
                            ),
                            "wake" => {
                                tracing::info!(
                                    "wake word detected: {} (score={:.3})",
                                    msg.word,
                                    msg.score
                                );
                                if !muted.load(Ordering::Relaxed)
                                    && !busy.load(Ordering::Relaxed)
                                    && crate::services::school::wake_word_allowed()
                                {
                                    let _ = action_tx.try_send(VoiceAction::WakeWord);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }

        pipe_task.abort();
        let _ = child.kill().await;
        if paused {
            tracing::info!("wake listener stopped: class recording or School Carry Mode");
            continue;
        }
        if !quit.load(Ordering::Relaxed) {
            tracing::warn!("wake listener exited; restarting in 2s");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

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
                // Dictation (#18) and the language tutor (#17) keep listening without the wake word.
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

async fn run_voice_turn(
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

    // Dictation (#18): everything said goes into the note until "finish note".
    if let Some(st) = crate::services::state().filter(|st| st.notes.is_active()) {
        // The sound of the note is kept trimmed (dead air cut); every other utterance is left alone.
        let (dir, cfg, samples) = (st.data_dir.clone(), st.config.clone(), pcm.clone());
        let _ = tokio::task::spawn_blocking(move || {
            crate::services::voicenotes::keep_dictation_audio(
                &dir,
                &cfg,
                &samples,
                mic::TARGET_RATE,
                chrono::Local::now(),
            )
        })
        .await;
        match crate::services::notes::classify(&heard) {
            crate::services::notes::Dictated::Text(t) => st.notes.append(&t),
            crate::services::notes::Dictated::Finish { text, telegram } => {
                st.notes.append(&text);
                crate::services::finish_note(&st, telegram);
            }
            crate::services::notes::Dictated::Cancel => st.notes.cancel(),
        }
        bus.emit(Event::Voice(VoiceState::Idle));
        bus.send(Command::Duck(false));
        return;
    }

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

    // Language tutor (#17): a tutor turn instead of the assistant.
    if let Some(st) =
        crate::services::state().filter(|st| st.modes.snapshot().tutor_on && !is_offline())
    {
        let lang = st.modes.snapshot().tutor_lang;
        let started = std::time::Instant::now();
        match tutor::turn(http, config, vcfg, &lang, &heard).await {
            Ok(r) => {
                bus.emit(Event::TutorCaption {
                    heard: r.heard,
                    correction: r.correction,
                    translation: r.translation,
                });
                bus.emit(Event::Answer {
                    text: r.reply.clone(),
                });
                bus.emit(Event::Voice(VoiceState::Speaking));
                if let Err(e) = say(http, config, &vcfg.voice_id, &r.reply).await {
                    tracing::warn!("tutor TTS failed: {e}");
                }
                let _ = st
                    .modes
                    .record_practice_seconds(started.elapsed().as_secs().max(5));
            }
            Err(e) => {
                tracing::warn!("tutor turn failed: {e:#}");
                bus.emit(Event::Voice(VoiceState::Error));
                tokio::time::sleep(Duration::from_millis(800)).await;
                // Do not loop on a failing connection.
                QUIET_TURNS.store(u32::MAX / 2, Ordering::Relaxed);
            }
        }
        bus.emit(Event::Voice(VoiceState::Idle));
        bus.send(Command::Duck(false));
        return;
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

/// Voice turns in a row in which nothing was understood (silence, errors).
static QUIET_TURNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// After a turn: listen again right away? True while dictating, and in tutor mode as long as the
/// learner keeps talking. Four silent turns end dictation (the note is saved), two pause the tutor.
fn keep_listening(_bus: &Bus) -> bool {
    let Some(st) = crate::services::state() else {
        return false;
    };
    let quiet = QUIET_TURNS.load(Ordering::Relaxed);
    if st.notes.is_active() {
        if quiet >= 4 {
            crate::services::finish_note(&st, false);
            return false;
        }
        return true;
    }
    // The language tutor (#17) and a running flashcard quiz (#U10) go on without the wake word.
    (st.modes.snapshot().tutor_on || st.study.is_active()) && !is_offline() && quiet < 2
}

/// The cloud cannot be reached: answer with the local llama.cpp model when one is selected and downloaded.
/// The reply goes out as `Event::OfflineAnswer` (and as an `Answer` that starts with "Offline answer: "). No tools. True = answered.
async fn offline_ai_reply(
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

async fn emit_offline_notice(bus: &Bus) {
    bus.emit(Event::Offline(true));
    bus.emit(Event::Toast(
        "Offline — timers & local controls still work".into(),
    ));
    let _ = tokio::task::spawn_blocking(tts::play_chime).await;
}

fn is_network_error(err: &anyhow::Error) -> bool {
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

/// Convenience helper for path checks in tests without touching disk unnecessarily.
#[allow(dead_code)]
fn _path_exists(p: &Path) -> bool {
    p.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_config_defaults_to_sonnet_5_5() {
        let cfg = VoiceConfig::default();
        assert_eq!(VoiceConfig::default_claude_model(), "claude-sonnet-5-5");
        assert_eq!(cfg.claude_model, "claude-sonnet-5-5");
        assert_eq!(cfg.calendar_model, "claude-sonnet-5-5");
    }

    #[test]
    fn network_error_detector_distinguishes_network_from_api_errors() {
        let conn_err = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "connection refused",
        ));
        assert!(is_network_error(&conn_err));

        let api_err = anyhow::anyhow!("Claude API failed (401 Unauthorized): invalid x-api-key");
        assert!(!is_network_error(&api_err));
    }
}
