//! The wake-word listener sidecar: finds its script and model, runs it and turns its output into actions.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::mic;
use super::mic::MicHandle;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::mpsc;

use super::config::VoiceConfig;

pub(super) enum VoiceAction {
    WakeWord,
    StartListening,
    StartListeningSilent,
    AskVision {
        path: String,
        prompt: String,
    },
    Speak(String),
    PlayChime,
    /// The mic button of a meeting's "Ask" tab: one spoken question about that meeting (its id).
    MeetingAsk(String),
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
        PathBuf::from("/opt/homepod/listener/listener.py"),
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

pub(super) async fn run_listener_sidecar(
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
