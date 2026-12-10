//! ReSpeaker 2-Mic HAT status LEDs (#21): three APA102 RGB LEDs on `/dev/spidev0.0`.
//!
//! Animations: Listening, Thinking, Speaking, Muted (solid red), Low Battery (slow red pulse) and
//! a glow that follows the music. The colours can be changed in the Web Control Panel. On a
//! desktop (no SPI device) the driver does nothing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::bus::{Event, VoiceState};
use crate::config::Config;
use crate::services::ServiceState;

pub const LED_COUNT: usize = 3;
const FPS: u64 = 30;
const LOW_BATTERY_PCT: f32 = 15.0;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LedConfig {
    pub enabled: bool,
    pub spi_path: String,
    /// Global brightness, 1-31 (APA102 5-bit).
    pub brightness: u8,
}

impl Default for LedConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            spi_path: "/dev/spidev0.0".into(),
            brightness: 8,
        }
    }
}

/// Colours as "#rrggbb". Saved in `<data_dir>/state/leds.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedColors {
    pub listening: String,
    pub thinking: String,
    pub speaking: String,
    pub music: String,
    /// Music beat glow on/off.
    pub music_glow: bool,
}

impl Default for LedColors {
    fn default() -> Self {
        Self {
            listening: "#00b4ff".into(),
            thinking: "#ffb000".into(),
            speaking: "#30e070".into(),
            music: "#b040ff".into(),
            music_glow: true,
        }
    }
}

pub type Rgb = [u8; 3];
const RED: Rgb = [255, 0, 0];
/// Listen-in: steady white, unlike any other state (Test only flashes white for a moment).
const LISTEN_IN_WHITE: Rgb = [200, 200, 200];

pub fn parse_hex(text: &str) -> Option<Rgb> {
    let h = text.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

fn scale(c: Rgb, k: f32) -> Rgb {
    let k = k.clamp(0.0, 1.0);
    [
        (c[0] as f32 * k) as u8,
        (c[1] as f32 * k) as u8,
        (c[2] as f32 * k) as u8,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LedMode {
    Off,
    Listening,
    Thinking,
    Speaking,
    Muted,
    /// A meeting is being recorded: one LED, steady soft red.
    Recording,
    LowBattery,
    /// Music is playing; the value is the bass level 0..1.
    Music(f32),
    /// Test pattern from the diagnostics tab: red, green, blue, white.
    Test,
    /// Someone listens in to the room through a Matrix call: all three steady white. Shown above
    /// everything else (also in travel mode) and cannot be configured away.
    ListenIn,
}

/// What the device is doing, from the bus. `mode()` picks the animation by priority.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LedInputs {
    pub voice: VoiceState,
    pub muted: bool,
    pub low_battery: bool,
    pub playing: bool,
    pub bass: f32,
    pub test: bool,
    pub recording: bool,
    pub listen_in: bool,
}

impl LedInputs {
    pub fn mode(&self, music_glow: bool) -> LedMode {
        if self.listen_in {
            return LedMode::ListenIn;
        }
        if self.test {
            return LedMode::Test;
        }
        if self.muted {
            return LedMode::Muted;
        }
        if self.recording {
            return LedMode::Recording;
        }
        match self.voice {
            VoiceState::Listening => return LedMode::Listening,
            VoiceState::Thinking => return LedMode::Thinking,
            VoiceState::Speaking => return LedMode::Speaking,
            VoiceState::Idle | VoiceState::Error => {}
        }
        if self.low_battery {
            LedMode::LowBattery
        } else if self.playing && music_glow {
            LedMode::Music(self.bass)
        } else {
            LedMode::Off
        }
    }
}

/// The three LED colours for `mode` at time `t` (seconds).
pub fn render(mode: LedMode, t: f32, colors: &LedColors) -> [Rgb; LED_COUNT] {
    let color = |hex: &str, fallback: Rgb| parse_hex(hex).unwrap_or(fallback);
    let wave = |hz: f32| 0.5 - 0.5 * (t * hz * std::f32::consts::TAU).cos();
    match mode {
        LedMode::Off => [[0; 3]; LED_COUNT],
        LedMode::Muted => [RED; LED_COUNT],
        LedMode::Recording => [scale(RED, 0.35), [0; 3], [0; 3]],
        // Breathing: all three together, never fully dark.
        LedMode::Listening => {
            [scale(
                color(&colors.listening, [0, 180, 255]),
                0.35 + 0.65 * wave(0.8),
            ); LED_COUNT]
        }
        // A light running around the three LEDs.
        LedMode::Thinking => {
            let c = color(&colors.thinking, [255, 176, 0]);
            let head = (t * 4.0) as usize % LED_COUNT;
            std::array::from_fn(|i| scale(c, if i == head { 1.0 } else { 0.12 }))
        }
        // Quick pulse, like a voice.
        LedMode::Speaking => {
            [scale(
                color(&colors.speaking, [48, 224, 112]),
                0.25 + 0.75 * wave(2.5),
            ); LED_COUNT]
        }
        // Slow pulse: one breath every four seconds.
        LedMode::LowBattery => [scale(RED, 0.05 + 0.6 * wave(0.25)); LED_COUNT],
        LedMode::Music(bass) => {
            [scale(
                color(&colors.music, [176, 64, 255]),
                0.08 + 0.92 * bass.clamp(0.0, 1.0),
            ); LED_COUNT]
        }
        LedMode::ListenIn => [LISTEN_IN_WHITE; LED_COUNT],
        LedMode::Test => {
            let step =
                [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]][(t * 2.0) as usize % 4];
            [step; LED_COUNT]
        }
    }
}

/// APA102 frame: start (4x 0x00), one [0xE0 | brightness, B, G, R] per LED, end (4x 0xFF).
pub fn apa102_frame(leds: &[Rgb], brightness: u8) -> Vec<u8> {
    let mut out = vec![0u8; 4];
    for c in leds {
        out.extend_from_slice(&[0xE0 | brightness.clamp(1, 31), c[2], c[1], c[0]]);
    }
    out.extend_from_slice(&[0xFF; 4]);
    out
}

pub struct LedService {
    state_path: PathBuf,
    colors: Mutex<LedColors>,
    inputs: Mutex<LedInputs>,
    /// True once the SPI device was opened.
    available: std::sync::atomic::AtomicBool,
    test_until: Mutex<Option<Instant>>,
}

impl LedService {
    pub fn new_in(data_dir: &Path) -> Self {
        let state_path = data_dir.join("state").join("leds.toml");
        let colors = std::fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            state_path,
            colors: Mutex::new(colors),
            inputs: Mutex::new(LedInputs::default()),
            available: std::sync::atomic::AtomicBool::new(false),
            test_until: Mutex::new(None),
        }
    }

    pub fn colors(&self) -> LedColors {
        self.colors.lock().unwrap().clone()
    }

    pub fn available(&self) -> bool {
        self.available.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Change colours (only the given ones). Each must be "#rrggbb".
    pub fn set_colors(&self, patch: &serde_json::Value) -> Result<LedColors> {
        let mut guard = self.colors.lock().unwrap();
        let c = &mut *guard;
        for (key, slot) in [
            ("listening", &mut c.listening),
            ("thinking", &mut c.thinking),
            ("speaking", &mut c.speaking),
            ("music", &mut c.music),
        ] {
            if let Some(v) = patch.get(key).and_then(serde_json::Value::as_str) {
                anyhow::ensure!(
                    parse_hex(v).is_some(),
                    "{key} must be a colour like #00b4ff"
                );
                *slot = v.trim().to_lowercase();
            }
        }
        if let Some(v) = patch.get("music_glow").and_then(serde_json::Value::as_bool) {
            c.music_glow = v;
        }
        if let Some(dir) = self.state_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.state_path, toml::to_string(c)?).context("save LED colours")?;
        Ok(c.clone())
    }

    /// Show red, green, blue, white for four seconds. Fails when there is no LED strip.
    pub fn test(&self) -> Result<()> {
        anyhow::ensure!(
            self.available(),
            "No LED strip found (the APA102 LEDs are driven on the device only)"
        );
        *self.test_until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(4));
        Ok(())
    }

    /// What the LEDs show right now (also used by the diagnostics tab).
    pub fn current_mode(&self) -> LedMode {
        let mut inputs = *self.inputs.lock().unwrap();
        inputs.test = self
            .test_until
            .lock()
            .unwrap()
            .is_some_and(|t| Instant::now() < t);
        inputs.bass = bass_level();
        inputs.recording = crate::services::meetings::recording();
        inputs.mode(self.colors.lock().unwrap().music_glow)
    }

    fn on_event(&self, ev: &Event) {
        let mut i = self.inputs.lock().unwrap();
        match ev {
            Event::Voice(v) => i.voice = *v,
            Event::Muted(m) => i.muted = *m,
            Event::Playing(p) => i.playing = *p,
            Event::Power(p) => {
                i.low_battery = p.available && !p.charging && p.percent < LOW_BATTERY_PCT
            }
            Event::ListenIn(on) => i.listen_in = *on,
            _ => {}
        }
    }
}

/// Bass level 0..1 from the music spectrum (lowest bands).
fn bass_level() -> f32 {
    let l = crate::services::spectrum::levels();
    ((l[0] + l[1] + l[2]) / 3.0).clamp(0.0, 1.0)
}

pub fn spawn(st: Arc<ServiceState>, config: &Config, rt: &tokio::runtime::Handle) {
    // Follow the device state in any case (cheap), so the diagnostics tab can show the mode.
    let mut rx = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => st_ev.leds.on_event(&ev),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let cfg: LedConfig = config.section("leds");
    if !cfg.enabled {
        return;
    }
    let mut spi = match std::fs::OpenOptions::new().write(true).open(&cfg.spi_path) {
        Ok(f) => f,
        Err(e) => {
            tracing::debug!(
                "LEDs unavailable ({}: {e}); status LEDs disabled",
                cfg.spi_path
            );
            return;
        }
    };
    st.leds
        .available
        .store(true, std::sync::atomic::Ordering::Relaxed);
    // The music levels behind the beat glow are only worked out when there are LEDs to show them.
    crate::services::spectrum::spawn(rt);
    // Own thread: SPI writes block for a moment and must not hold up the async workers.
    let _ = std::thread::Builder::new()
        .name("leds".into())
        .spawn(move || {
            let start = Instant::now();
            let mut last: Vec<u8> = Vec::new();
            loop {
                let mode = st.leds.current_mode();
                let dark = crate::services::guards::travel_mode()
                    || !crate::services::power_save::leds_on();
                let pixels = if dark && mode != LedMode::ListenIn {
                    [[0; 3]; LED_COUNT] // Travel mode: LEDs off
                } else {
                    render(mode, start.elapsed().as_secs_f32(), &st.leds.colors())
                };
                let frame = apa102_frame(&pixels, cfg.brightness);
                if frame != last {
                    if let Err(e) = spi.write_all(&frame) {
                        tracing::warn!("LED write failed: {e}; status LEDs stopped");
                        st.leds
                            .available
                            .store(false, std::sync::atomic::Ordering::Relaxed);
                        return;
                    }
                    last = frame;
                }
                std::thread::sleep(Duration::from_millis(1000 / FPS));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apa102_frames_are_bgr_with_start_and_end() {
        let frame = apa102_frame(&[[1, 2, 3], [255, 0, 0], [0, 0, 0]], 8);
        assert_eq!(frame.len(), 4 + 3 * 4 + 4);
        assert_eq!(&frame[..4], &[0, 0, 0, 0]);
        assert_eq!(&frame[4..8], &[0xE8, 3, 2, 1]);
        assert_eq!(&frame[8..12], &[0xE8, 0, 0, 255]);
        assert_eq!(&frame[16..], &[0xFF; 4]);
        // Brightness is kept inside the 5 bits.
        assert_eq!(apa102_frame(&[[0; 3]], 200)[4], 0xFF);
        assert_eq!(apa102_frame(&[[0; 3]], 0)[4], 0xE1);
    }

    #[test]
    fn mode_priority() {
        let mut i = LedInputs {
            playing: true,
            bass: 0.5,
            ..Default::default()
        };
        assert_eq!(i.mode(true), LedMode::Music(0.5));
        assert_eq!(i.mode(false), LedMode::Off);
        i.low_battery = true;
        assert_eq!(i.mode(true), LedMode::LowBattery);
        i.voice = VoiceState::Thinking;
        assert_eq!(i.mode(true), LedMode::Thinking);
        i.recording = true;
        assert_eq!(i.mode(true), LedMode::Recording);
        assert_eq!(
            render(LedMode::Recording, 9.9, &LedColors::default()),
            [[89, 0, 0], [0; 3], [0; 3]]
        );
        i.muted = true;
        assert_eq!(i.mode(true), LedMode::Muted);
        i.test = true;
        assert_eq!(i.mode(true), LedMode::Test);
        // Listen-in beats everything, and is steady (the same at any time).
        i.listen_in = true;
        assert_eq!(i.mode(true), LedMode::ListenIn);
        let c = LedColors::default();
        let a = render(LedMode::ListenIn, 0.0, &c);
        assert!((1..50).all(|k| render(LedMode::ListenIn, k as f32 * 0.13, &c) == a));
        for m in [
            LedMode::Muted,
            LedMode::Recording,
            LedMode::Listening,
            LedMode::Speaking,
            LedMode::LowBattery,
            LedMode::Music(1.0),
            LedMode::Off,
        ] {
            assert_ne!(
                render(m, 0.0, &c),
                a,
                "{m:?} must look different from listen-in"
            );
        }
        let svc = LedService::new_in(
            &std::env::temp_dir().join(format!("homepot-leds-li-{}", std::process::id())),
        );
        svc.on_event(&Event::ListenIn(true));
        assert_eq!(svc.current_mode(), LedMode::ListenIn);
        svc.on_event(&Event::ListenIn(false));
        assert_ne!(svc.current_mode(), LedMode::ListenIn);
    }

    #[test]
    fn animations() {
        let c = LedColors::default();
        assert_eq!(render(LedMode::Muted, 3.3, &c), [[255, 0, 0]; 3]);
        assert_eq!(render(LedMode::Off, 1.0, &c), [[0; 3]; 3]);
        // Thinking: exactly one bright LED, and it moves.
        let a = render(LedMode::Thinking, 0.0, &c);
        let b = render(LedMode::Thinking, 0.3, &c);
        assert_eq!(a.iter().filter(|l| l[0] == 255).count(), 1);
        assert_ne!(a, b);
        // Low battery: red only, slow (dark at 0 s, bright at 2 s).
        let dark = render(LedMode::LowBattery, 0.0, &c)[0];
        let bright = render(LedMode::LowBattery, 2.0, &c)[0];
        assert!(dark[0] < 20 && bright[0] > 150 && bright[1] == 0 && bright[2] == 0);
        // Music: louder bass = brighter.
        assert!(
            render(LedMode::Music(0.9), 0.0, &c)[0][0] > render(LedMode::Music(0.1), 0.0, &c)[0][0]
        );
        // Listening never goes dark.
        assert!((0..40).all(|i| render(LedMode::Listening, i as f32 * 0.05, &c)[0][2] > 60));
    }

    #[test]
    fn colours_are_validated_and_saved() {
        let dir = std::env::temp_dir().join(format!("homepot-leds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let leds = LedService::new_in(&dir);
        assert_eq!(parse_hex("#00B4ff"), Some([0, 180, 255]));
        assert_eq!(parse_hex("00b4ff"), None);
        assert_eq!(parse_hex("#ččč"), None);
        assert!(leds
            .set_colors(&serde_json::json!({"listening": "blue"}))
            .is_err());
        leds.set_colors(&serde_json::json!({"listening": "#FF8800", "music_glow": false}))
            .unwrap();
        let again = LedService::new_in(&dir);
        assert_eq!(again.colors().listening, "#ff8800");
        assert!(!again.colors().music_glow);
        assert!(again.test().is_err(), "no LED strip on a desktop");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
