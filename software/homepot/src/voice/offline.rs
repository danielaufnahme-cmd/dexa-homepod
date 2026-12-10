//! Offline emergency voice pack (#24, Pi 5).
//!
//! While `Event::Offline(true)` is active the voice turn runs with no internet at all:
//! speech-to-text by Vosk (small model, `listener/offline_stt.py`), a small local command parser
//! (timers, alarms, volume, clock/date, cached music) and speech by the Piper TTS command line.
//!
//! On a development PC without Vosk / Piper every function here returns an error and the caller
//! falls back to a chime: nothing panics and nothing is required to build or test.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{Local, Timelike};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::process::Command as TokioCommand;

use crate::bus::{Bus, Command, Event};
use crate::config::Config;
use crate::services::ServiceState;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct OfflineVoiceConfig {
    pub enabled: bool,
    pub python: String,
    /// `listener/offline_stt.py`; empty = look in the usual places.
    pub stt_script: String,
    /// Vosk model folder; empty = `<data_dir>/models/vosk`.
    pub vosk_model: String,
    pub piper_bin: String,
    /// Piper voice (`.onnx`); empty = `<data_dir>/models/piper/voice.onnx`.
    pub piper_model: String,
}

impl Default for OfflineVoiceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            python: "python3".into(),
            stt_script: String::new(),
            vosk_model: String::new(),
            piper_bin: "piper".into(),
            piper_model: String::new(),
        }
    }
}

impl OfflineVoiceConfig {
    pub fn load(config: &Config) -> Self {
        config.section("offline_voice")
    }

    fn script(&self) -> Option<PathBuf> {
        if !self.stt_script.trim().is_empty() {
            let p = PathBuf::from(self.stt_script.trim());
            return p.is_file().then_some(p);
        }
        [
            "listener/offline_stt.py",
            "software/listener/offline_stt.py",
            "../listener/offline_stt.py",
            "/opt/homepot/listener/offline_stt.py",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
    }

    fn vosk_model_dir(&self) -> PathBuf {
        if self.vosk_model.trim().is_empty() {
            crate::config::data_dir().join("models").join("vosk")
        } else {
            PathBuf::from(self.vosk_model.trim())
        }
    }

    fn piper_model_file(&self) -> PathBuf {
        if self.piper_model.trim().is_empty() {
            crate::config::data_dir()
                .join("models")
                .join("piper")
                .join("voice.onnx")
        } else {
            PathBuf::from(self.piper_model.trim())
        }
    }
}

fn scratch_file(name: &str) -> PathBuf {
    let dir = crate::config::data_dir().join("tmp");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("{}-{name}", std::process::id()))
}

/// Speech to text with Vosk. `samples` = 16 kHz mono.
pub async fn transcribe(cfg: &OfflineVoiceConfig, samples: &[i16]) -> Result<String> {
    anyhow::ensure!(cfg.enabled, "offline voice is switched off");
    let script = cfg.script().context("listener/offline_stt.py not found")?;
    let model = cfg.vosk_model_dir();
    anyhow::ensure!(
        model.is_dir(),
        "Vosk model folder {} is missing",
        model.display()
    );

    let wav = scratch_file("offline-stt.wav");
    tokio::fs::write(&wav, super::stt::encode_wav_16k_mono(samples)).await?;
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        TokioCommand::new(&cfg.python)
            .arg(&script)
            .arg("--model")
            .arg(&model)
            .arg(&wav)
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let _ = tokio::fs::remove_file(&wav).await;
    let out = out.context("Vosk timed out")??;
    anyhow::ensure!(
        out.status.success(),
        "Vosk is not installed or failed (exit {:?})",
        out.status.code()
    );
    #[derive(Deserialize)]
    struct Line {
        text: String,
    }
    let line: Line = serde_json::from_slice(&out.stdout).context("parse Vosk output")?;
    Ok(line.text.trim().to_owned())
}

/// Text to speech with the Piper command line, played through the speaker.
pub async fn speak(cfg: &OfflineVoiceConfig, text: &str) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    anyhow::ensure!(cfg.enabled, "offline voice is switched off");
    let model = cfg.piper_model_file();
    anyhow::ensure!(
        model.is_file(),
        "Piper voice {} is missing",
        model.display()
    );

    let wav = scratch_file("offline-tts.wav");
    let mut child = TokioCommand::new(&cfg.piper_bin)
        .arg("--model")
        .arg(&model)
        .arg("--output_file")
        .arg(&wav)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("start piper")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
    }
    let status = tokio::time::timeout(Duration::from_secs(30), child.wait())
        .await
        .context("piper timed out")??;
    anyhow::ensure!(status.success(), "piper failed");
    let bytes = tokio::fs::read(&wav).await?;
    let _ = tokio::fs::remove_file(&wav).await;
    tokio::task::spawn_blocking(move || super::tts::play_audio_bytes(bytes, "wav")).await?
}

// ------------------------------------------------------------------ local commands

#[derive(Debug, Clone, PartialEq)]
pub enum OfflineIntent {
    Timer {
        seconds: u64,
    },
    Alarm {
        hour: u8,
        minute: u8,
    },
    Time,
    Date,
    /// Play cached music: everything, or what matches the words.
    Music(Option<String>),
    VolumeUp,
    VolumeDown,
    Volume(u32),
    Stop,
    Unknown,
}

fn word_value(w: &str) -> Option<u64> {
    Some(match w {
        "zero" | "oh" => 0,
        "a" | "an" | "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        "hundred" => 100,
        _ => return w.parse().ok(),
    })
}

/// Read one spoken number starting at `words[i]` ("twenty five", "45", "a").
/// Returns (value, words used).
fn read_number(words: &[&str], i: usize) -> Option<(u64, usize)> {
    let first = word_value(words.get(i)?)?;
    if (20..100).contains(&first) && first % 10 == 0 {
        if let Some(unit) = words
            .get(i + 1)
            .and_then(|w| word_value(w))
            .filter(|u| (1..10).contains(u))
        {
            return Some((first + unit, 2));
        }
    }
    Some((first, 1))
}

/// All numbers in the sentence, each with the word that follows it.
fn numbers_with_units<'a>(words: &[&'a str]) -> Vec<(u64, &'a str)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        // "a"/"an" only counts as "one" right before a unit ("a minute", "an hour").
        let article = matches!(words[i], "a" | "an");
        match read_number(words, i) {
            Some((n, used)) => {
                let unit = words.get(i + used).copied().unwrap_or("");
                if !article
                    || unit.starts_with("minute")
                    || unit.starts_with("hour")
                    || unit.starts_with("second")
                {
                    out.push((n, unit));
                }
                i += used;
            }
            None => i += 1,
        }
    }
    out
}

/// Understand a transcript without any network. English, as spoken to Vosk (words, not digits).
pub fn parse_intent(transcript: &str) -> OfflineIntent {
    let clean: String = transcript
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    let has = |w: &str| words.contains(&w);
    let nums = numbers_with_units(&words);

    if has("timer") || has("countdown") {
        let mut seconds = 0u64;
        for (n, unit) in &nums {
            if unit.starts_with("hour") {
                seconds += n * 3600;
            } else if unit.starts_with("minute") {
                seconds += n * 60;
            } else if unit.starts_with("second") {
                seconds += n;
            }
        }
        if clean.contains("half an hour") || clean.contains("half hour") {
            seconds = seconds.saturating_sub(3600) + 1800;
        }
        if seconds == 0 {
            // "timer five" = minutes.
            seconds = nums.first().map(|(n, _)| n * 60).unwrap_or(0);
        }
        return if (1..=24 * 3600).contains(&seconds) {
            OfflineIntent::Timer { seconds }
        } else {
            OfflineIntent::Unknown
        };
    }

    if has("alarm") || clean.contains("wake me") {
        let Some(&(h, _)) = nums.first() else {
            return OfflineIntent::Unknown;
        };
        let mut hour = h;
        let mut minute = nums.get(1).map(|(m, _)| *m).unwrap_or(0);
        if clean.contains("half past") {
            minute = 30;
        } else if clean.contains("quarter past") {
            minute = 15;
        }
        let pm = clean.contains(" p m") || has("pm") || has("evening") || has("afternoon");
        let am = clean.contains(" a m") || has("am") || has("morning");
        if pm && hour < 12 {
            hour += 12;
        } else if am && hour == 12 {
            hour = 0;
        }
        return if hour < 24 && minute < 60 {
            OfflineIntent::Alarm {
                hour: hour as u8,
                minute: minute as u8,
            }
        } else {
            OfflineIntent::Unknown
        };
    }

    if has("volume") || has("louder") || has("quieter") {
        if let Some(&(n, _)) = nums.first() {
            if n <= 100 {
                return OfflineIntent::Volume(n as u32);
            }
        }
        if has("up") || has("louder") || has("higher") {
            return OfflineIntent::VolumeUp;
        }
        if has("down") || has("quieter") || has("lower") {
            return OfflineIntent::VolumeDown;
        }
    }

    if has("stop") || has("pause") || has("quiet") {
        return OfflineIntent::Stop;
    }
    if has("date") || has("day") && (has("what") || has("which")) {
        return OfflineIntent::Date;
    }
    if has("time") || has("clock") {
        return OfflineIntent::Time;
    }
    if has("play") || has("music") || has("song") || has("songs") {
        let query: Vec<&str> = words
            .iter()
            .copied()
            .filter(|w| {
                !matches!(
                    *w,
                    "play"
                        | "some"
                        | "music"
                        | "song"
                        | "songs"
                        | "my"
                        | "the"
                        | "please"
                        | "offline"
                        | "by"
                        | "a"
                )
            })
            .collect();
        return OfflineIntent::Music((!query.is_empty()).then(|| query.join(" ")));
    }
    OfflineIntent::Unknown
}

fn spoken_duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    let part = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(part(h, "hour"));
    }
    if m > 0 {
        parts.push(part(m, "minute"));
    }
    if s > 0 || parts.is_empty() {
        parts.push(part(s, "second"));
    }
    parts.join(" ")
}

pub const OFFLINE_HELP: &str =
    "I'm offline right now. I can still set timers and alarms, change the volume, tell the time, and play saved music.";

/// Carry out a local command and return the sentence to say.
pub async fn execute(intent: OfflineIntent, st: &Arc<ServiceState>, bus: &Bus) -> String {
    match intent {
        OfflineIntent::Timer { seconds } => match st.timers.add_timer(seconds, "") {
            Ok(_) => format!("Timer set for {}.", spoken_duration(seconds)),
            Err(e) => format!("I could not set the timer: {e}"),
        },
        OfflineIntent::Alarm { hour, minute } => {
            match st.timers.add_alarm(hour, minute, "", None, false, false) {
                Ok(_) => format!("Alarm set for {hour:02}:{minute:02}."),
                Err(e) => format!("I could not set the alarm: {e}"),
            }
        }
        OfflineIntent::Time => {
            let now = Local::now();
            format!("It is {:02}:{:02}.", now.hour(), now.minute())
        }
        OfflineIntent::Date => Local::now().format("Today is %A, %B %-d.").to_string(),
        OfflineIntent::Music(query) => match st.music.play_cached(query.as_deref()).await {
            Ok(msg) => msg,
            Err(e) => e.to_string(),
        },
        OfflineIntent::VolumeUp => {
            bus.send(Command::VolumeDelta(0.12));
            "Louder.".into()
        }
        OfflineIntent::VolumeDown => {
            bus.send(Command::VolumeDelta(-0.12));
            "Quieter.".into()
        }
        OfflineIntent::Volume(pct) => {
            bus.send(Command::SetVolume(pct as f32 / 100.0));
            bus.emit(Event::Toast(format!("Volume {pct}%")));
            format!("Volume {pct} percent.")
        }
        OfflineIntent::Stop => {
            st.music.pause();
            bus.emit(Event::Playing(false));
            "Stopped.".into()
        }
        OfflineIntent::Unknown => OFFLINE_HELP.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_numbers_and_timers() {
        assert_eq!(
            parse_intent("set a timer for five minutes"),
            OfflineIntent::Timer { seconds: 300 }
        );
        assert_eq!(
            parse_intent("timer twenty five minutes"),
            OfflineIntent::Timer { seconds: 1500 }
        );
        assert_eq!(
            parse_intent("set a timer for one hour and thirty minutes"),
            OfflineIntent::Timer { seconds: 5400 }
        );
        assert_eq!(
            parse_intent("start a timer for a minute"),
            OfflineIntent::Timer { seconds: 60 }
        );
        assert_eq!(
            parse_intent("timer for half an hour"),
            OfflineIntent::Timer { seconds: 1800 }
        );
        assert_eq!(
            parse_intent("timer 90 seconds"),
            OfflineIntent::Timer { seconds: 90 }
        );
        assert_eq!(
            parse_intent("timer ten"),
            OfflineIntent::Timer { seconds: 600 }
        );
        assert_eq!(parse_intent("set a timer"), OfflineIntent::Unknown);
    }

    #[test]
    fn alarms_clock_volume_and_music() {
        assert_eq!(
            parse_intent("set an alarm for seven thirty"),
            OfflineIntent::Alarm {
                hour: 7,
                minute: 30
            }
        );
        assert_eq!(
            parse_intent("wake me up at six"),
            OfflineIntent::Alarm { hour: 6, minute: 0 }
        );
        assert_eq!(
            parse_intent("alarm at six forty five p m"),
            OfflineIntent::Alarm {
                hour: 18,
                minute: 45
            }
        );
        assert_eq!(
            parse_intent("set an alarm for half past eight"),
            OfflineIntent::Alarm {
                hour: 8,
                minute: 30
            }
        );
        assert_eq!(parse_intent("alarm at ninety"), OfflineIntent::Unknown);

        assert_eq!(parse_intent("what time is it"), OfflineIntent::Time);
        assert_eq!(parse_intent("what's the date today"), OfflineIntent::Date);
        assert_eq!(parse_intent("volume up"), OfflineIntent::VolumeUp);
        assert_eq!(
            parse_intent("turn the volume down"),
            OfflineIntent::VolumeDown
        );
        assert_eq!(parse_intent("volume forty"), OfflineIntent::Volume(40));
        assert_eq!(parse_intent("play some music"), OfflineIntent::Music(None));
        assert_eq!(
            parse_intent("play miles davis"),
            OfflineIntent::Music(Some("miles davis".into()))
        );
        assert_eq!(parse_intent("stop"), OfflineIntent::Stop);
        assert_eq!(
            parse_intent("what is the capital of peru"),
            OfflineIntent::Unknown
        );
    }

    #[tokio::test]
    async fn local_commands_run_without_any_network() {
        let dir = std::env::temp_dir().join(format!("homepot-offline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());

        assert_eq!(
            execute(OfflineIntent::Timer { seconds: 300 }, &st, &bus).await,
            "Timer set for 5 minutes."
        );
        assert_eq!(st.timers.list_all().0.len(), 1);
        assert_eq!(
            execute(OfflineIntent::Alarm { hour: 7, minute: 5 }, &st, &bus).await,
            "Alarm set for 07:05."
        );
        assert_eq!(st.timers.list_all().1.len(), 1);
        assert!(execute(OfflineIntent::Music(None), &st, &bus)
            .await
            .contains("No offline music"));
        assert!(execute(OfflineIntent::Time, &st, &bus)
            .await
            .starts_with("It is "));
        assert_eq!(
            execute(OfflineIntent::Unknown, &st, &bus).await,
            OFFLINE_HELP
        );

        // Vosk / Piper are not installed here: an error, never a panic.
        let cfg = OfflineVoiceConfig {
            vosk_model: dir.join("none").to_string_lossy().into(),
            ..Default::default()
        };
        assert!(transcribe(&cfg, &[0i16; 1600]).await.is_err());
        let cfg = OfflineVoiceConfig {
            piper_model: dir.join("none.onnx").to_string_lossy().into(),
            ..Default::default()
        };
        assert!(speak(&cfg, "hello").await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
