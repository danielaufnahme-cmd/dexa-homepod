//! Hardware diagnostics for the Web Control Panel (#25): microphone level, speaker sweep,
//! camera frame rate and frame test, touch test, INA219 readings, button monitor, LEDs and
//! CPU temperature / throttling.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use crate::bus::{Command, Event};
use crate::services::ServiceState;

/// Microphone level as f32 bits (RMS 0..1), written by the voice task. NaN bits = no microphone.
static MIC_RMS: AtomicU32 = AtomicU32::new(u32::MAX);
static MIC_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Called by the voice task about ten times a second.
pub fn set_mic_rms(rms: f32) {
    MIC_RMS.store(rms.to_bits(), Ordering::Relaxed);
    *MIC_AT.lock().unwrap() = Some(Instant::now());
}

/// RMS 0..1 -> dBFS (-90 for silence).
pub fn dbfs(rms: f32) -> f32 {
    if rms <= 0.000_03 {
        -90.0
    } else {
        (20.0 * rms.log10()).max(-90.0)
    }
}

/// Microphone level in dBFS, if the microphone delivered sound within the last two seconds.
pub fn mic_dbfs() -> Option<f32> {
    let fresh = MIC_AT
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed().as_secs() < 2);
    let rms = f32::from_bits(MIC_RMS.load(Ordering::Relaxed));
    (fresh && rms.is_finite()).then(|| dbfs(rms))
}

/// Raspberry Pi `vcgencmd get_throttled` flags.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Throttle {
    pub raw: String,
    pub under_voltage: bool,
    pub freq_capped: bool,
    pub throttled: bool,
    pub temp_limit: bool,
    /// Any of the above has happened since boot.
    pub happened_since_boot: bool,
}

/// "throttled=0x50005" -> flags.
pub fn parse_throttled(output: &str) -> Option<Throttle> {
    let hex = output.trim().strip_prefix("throttled=0x")?;
    let bits = u32::from_str_radix(hex, 16).ok()?;
    Some(Throttle {
        raw: format!("0x{hex}"),
        under_voltage: bits & 0x1 != 0,
        freq_capped: bits & 0x2 != 0,
        throttled: bits & 0x4 != 0,
        temp_limit: bits & 0x8 != 0,
        happened_since_boot: bits & 0xF0000 != 0,
    })
}

async fn read_throttle() -> Option<Throttle> {
    let out = tokio::process::Command::new("vcgencmd")
        .arg("get_throttled")
        .output()
        .await
        .ok()?;
    parse_throttled(&String::from_utf8_lossy(&out.stdout))
}

/// A 16 kHz mono WAV: a sine sweep from `from_hz` to `to_hz` (logarithmic), with soft ends.
pub fn sweep_wav(from_hz: f32, to_hz: f32, seconds: f32, volume: f32) -> Vec<u8> {
    const RATE: u32 = 16_000;
    let n = (seconds * RATE as f32) as usize;
    let mut out = Vec::with_capacity(44 + n * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + n as u32 * 2).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(n as u32 * 2).to_le_bytes());
    let ratio = (to_hz / from_hz).ln();
    let mut phase = 0.0f32;
    for i in 0..n {
        let pos = i as f32 / n as f32;
        let hz = from_hz * (ratio * pos).exp();
        phase += std::f32::consts::TAU * hz / RATE as f32;
        let fade = (pos * 20.0).min(1.0).min((1.0 - pos) * 20.0);
        let sample = (phase.sin() * volume.clamp(0.0, 1.0) * fade * 32_767.0) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ButtonPress {
    pub button: String,
    pub press: String,
    pub time: String,
}

#[derive(Default)]
pub struct DiagService {
    presses: Mutex<VecDeque<ButtonPress>>,
    camera_fps: Mutex<Option<(f32, Instant)>>,
    touch_active: Mutex<bool>,
    touch_taps: Mutex<Vec<(f32, f32)>>,
}

impl DiagService {
    pub fn note_button(&self, button: &str, press: &str) {
        let mut p = self.presses.lock().unwrap();
        if p.len() >= 12 {
            p.pop_front();
        }
        p.push_back(ButtonPress {
            button: button.into(),
            press: press.into(),
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
        });
    }

    pub fn note_camera_fps(&self, fps: f32) {
        *self.camera_fps.lock().unwrap() = Some((fps, Instant::now()));
    }

    /// Frames per second the camera loop reports, if it reported in the last 15 s.
    pub fn camera_fps(&self) -> Option<f32> {
        self.camera_fps
            .lock()
            .unwrap()
            .filter(|(_, t)| t.elapsed().as_secs() < 15)
            .map(|(f, _)| f)
    }

    pub fn touch_start(&self) {
        *self.touch_active.lock().unwrap() = true;
        self.touch_taps.lock().unwrap().clear();
    }

    pub fn touch_tap(&self, x: f32, y: f32) {
        let mut taps = self.touch_taps.lock().unwrap();
        if *self.touch_active.lock().unwrap() && taps.len() < 50 {
            taps.push((x, y));
        }
    }

    pub fn touch_done(&self) {
        *self.touch_active.lock().unwrap() = false;
    }

    pub fn touch_state(&self) -> Value {
        json!({"active": *self.touch_active.lock().unwrap(), "taps": *self.touch_taps.lock().unwrap()})
    }
}

/// Raw level (0 / 1) of a button pin as the button poller last read it; None without hardware.
fn gpio_level(pin: u32) -> Option<u8> {
    crate::buttons::last_level(pin).map(u8::from)
}

/// Everything the diagnostics tab shows.
pub async fn status(st: &Arc<ServiceState>) -> Value {
    let sys = crate::services::health::read_system_status(&st.data_dir);
    let power = st.power.snapshot();
    let buttons: crate::buttons::ButtonsConfig = st.config.section("buttons");
    let gpio: Vec<Value> = [
        ("Power", buttons.power),
        ("Mute", buttons.mute),
        ("Mode", buttons.mode),
        ("Aux mode", buttons.aux_mode),
    ]
    .into_iter()
    .map(|(name, pin)| json!({"name": name, "pin": pin, "level": gpio_level(pin)}))
    .collect();
    json!({
        "mic_db": mic_dbfs(),
        "camera": {
            "running": st.vision.fresh_camera_frame().is_some(),
            "fps": st.diag.camera_fps(),
        },
        "power": {"available": power.available, "voltage": power.voltage, "current_a": power.current_a, "watts": power.watts, "percent": power.percent},
        "buttons": {"gpio": gpio, "active_low": buttons.active_low, "presses": st.diag.presses.lock().unwrap().iter().rev().collect::<Vec<_>>()},
        "leds": {"available": st.leds.available(), "mode": format!("{:?}", st.leds.current_mode())},
        "touch": st.diag.touch_state(),
        "radar": st.radar.snapshot_json(),
        "radar_text": st.radar.status_text(),
        "cpu": {
            "temp_c": sys.cpu_temp_c,
            "load_1m": std::fs::read_to_string("/proc/loadavg").ok().and_then(|s| s.split_whitespace().next()?.parse::<f32>().ok()),
            "throttle": read_throttle().await,
        },
    })
}

/// Take one full-resolution camera frame and report its size.
pub async fn camera_test(st: &Arc<ServiceState>) -> anyhow::Result<Value> {
    let started = Instant::now();
    let path = st
        .vision
        .capture_hires()
        .await
        .ok_or_else(|| anyhow::anyhow!("No camera picture. Is the camera connected?"))?;
    let bytes = tokio::fs::read(&path).await?;
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()?
        .into_dimensions()?;
    Ok(
        json!({"ok": true, "width": w, "height": h, "bytes": bytes.len(), "ms": started.elapsed().as_millis() as u64}),
    )
}

/// Play a 3 s sweep (150 Hz to 6 kHz) on the speaker.
pub fn speaker_sweep(st: &Arc<ServiceState>) {
    let bus = st.bus.clone();
    tokio::task::spawn_blocking(move || {
        bus.send(Command::Duck(true));
        if let Err(e) =
            crate::voice::tts::play_audio_bytes(sweep_wav(150.0, 6000.0, 3.0, 0.5), "wav")
        {
            tracing::warn!("speaker sweep failed: {e:#}");
        }
        bus.send(Command::Duck(false));
    });
}

pub fn touch_test(st: &Arc<ServiceState>, on: bool) {
    if on {
        st.diag.touch_start();
        st.bus.emit(Event::WakeScreen);
    } else {
        st.diag.touch_done();
    }
    st.bus.emit(Event::TouchTest(on));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle_flags() {
        let t = parse_throttled("throttled=0x50005\n").unwrap();
        assert!(
            t.under_voltage
                && t.throttled
                && !t.freq_capped
                && !t.temp_limit
                && t.happened_since_boot
        );
        assert_eq!(
            parse_throttled("throttled=0x0").unwrap(),
            Throttle {
                raw: "0x0".into(),
                ..Default::default()
            }
        );
        assert!(parse_throttled("command not found").is_none());
    }

    #[test]
    fn levels_in_db() {
        assert_eq!(dbfs(0.0), -90.0);
        assert!((dbfs(1.0)).abs() < 0.01);
        assert!((dbfs(0.1) + 20.0).abs() < 0.01);
    }

    #[test]
    fn sweep_is_a_playable_wav() {
        let wav = sweep_wav(150.0, 6000.0, 1.0, 0.5);
        assert_eq!(wav.len(), 44 + 16_000 * 2);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(crate::services::web_voice::audio_ext(&wav), Some("wav"));
        let peak = wav[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()
            .unwrap();
        assert!((15_000..=16_500).contains(&peak), "{peak}");
        // Soft start: the first sample is silent.
        assert_eq!(&wav[44..46], &[0, 0]);
    }

    #[test]
    fn touch_taps_are_kept_only_during_a_test() {
        let d = DiagService::default();
        d.touch_tap(1.0, 2.0);
        assert_eq!(d.touch_state()["taps"].as_array().unwrap().len(), 0);
        d.touch_start();
        d.touch_tap(10.0, 20.0);
        d.touch_done();
        d.touch_tap(3.0, 4.0);
        assert_eq!(
            d.touch_state(),
            json!({"active": false, "taps": [[10.0, 20.0]]})
        );
        d.note_button("Mute", "Short");
        assert_eq!(d.presses.lock().unwrap()[0].button, "Mute");
        assert!(d.camera_fps().is_none());
    }
}
