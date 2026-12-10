//! Pure-Rust lightweight DSP sound guard on 16 kHz mono 10 ms frames.
//!
//! Detects smoke alarms (3.1–3.2 kHz narrowband), glass breaks (sharp >4 kHz
//! broadband spike + decay), dog barks (rhythmic 300–1200 Hz bursts), and baby
//! cries (sustained 400–650 Hz harmonic energy) with a 30 s per-kind cooldown.

use std::collections::VecDeque;
use std::f32::consts::PI;

pub const SAMPLE_RATE: f32 = 16_000.0;
#[cfg(test)]
pub const FRAME_SAMPLES: usize = 160; // 10 ms at 16 kHz
const COOLDOWN_FRAMES: u64 = 3_000; // 30 s * 100 frames/s

#[derive(Debug, Clone, PartialEq)]
pub struct SoundDetection {
    pub kind: &'static str,
    pub confidence: f32,
}

/// Goertzel power estimate at `target_hz` for `samples` at `SAMPLE_RATE`.
fn goertzel_power(samples: &[i16], target_hz: f32) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let n = samples.len() as f32;
    let omega = 2.0 * PI * target_hz / SAMPLE_RATE;
    let coeff = 2.0 * omega.cos();
    let mut s0;
    let mut s1 = 0.0_f32;
    let mut s2 = 0.0_f32;
    for &x in samples {
        s0 = (x as f32 / 32_768.0) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (power / (n * n * 0.25)).max(0.0)
}

fn frame_energy(samples: &[i16]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut sum_sq = 0.0_f32;
    let mut hf_sq = 0.0_f32;
    let mut prev = samples[0] as f32 / 32_768.0;
    for &s in samples {
        let x = s as f32 / 32_768.0;
        sum_sq += x * x;
        let d = x - prev;
        hf_sq += d * d;
        prev = x;
    }
    let n = samples.len() as f32;
    let mean_sq = sum_sq / n;
    // First-difference emphasizes frequencies > ~4 kHz at 16 kHz sample rate.
    let hf_ratio = if mean_sq > 1e-9 {
        (hf_sq / n) / (2.0 * mean_sq)
    } else {
        0.0
    };
    (mean_sq, hf_ratio.clamp(0.0, 2.0))
}

pub struct SoundGuard {
    frame_idx: u64,
    last_alert: [u64; 6], // smoke, glass, bark, cry, knock, loud
    // Smoke alarm state
    smoke_hist: VecDeque<bool>,
    // Glass break state
    bg_rms: f32,
    glass_spike_frame: Option<u64>,
    glass_spike_peak: f32,
    glass_decay_frames: u32,
    // Dog bark state
    bark_in_burst: bool,
    bark_burst_len: u32,
    bark_gap_len: u32,
    bark_events: VecDeque<u64>,
    // Baby cry state
    cry_hist: VecDeque<bool>,
    // Knocking state: length of the thump in progress, and when the recent thumps started
    knock_len: u32,
    knock_quiet: u32,
    knock_times: VecDeque<u64>,
    // Loud noise state
    loud_hist: VecDeque<bool>,
}

impl Default for SoundGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundGuard {
    pub fn new() -> Self {
        Self {
            frame_idx: 0,
            last_alert: [0; 6],
            smoke_hist: VecDeque::with_capacity(120),
            bg_rms: 0.005,
            glass_spike_frame: None,
            glass_spike_peak: 0.0,
            glass_decay_frames: 0,
            bark_in_burst: false,
            bark_burst_len: 0,
            bark_gap_len: 0,
            bark_events: VecDeque::with_capacity(12),
            cry_hist: VecDeque::with_capacity(160),
            knock_len: 0,
            knock_quiet: 0,
            knock_times: VecDeque::with_capacity(8),
            loud_hist: VecDeque::with_capacity(110),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    fn can_alert(&self, idx: usize) -> bool {
        let last = self.last_alert[idx];
        last == 0 || self.frame_idx.saturating_sub(last) >= COOLDOWN_FRAMES
    }

    fn mark_alert(&mut self, idx: usize) {
        self.last_alert[idx] = self.frame_idx;
    }

    /// Process one 10 ms frame (160 samples at 16 kHz) and return any triggered alerts.
    pub fn process_frame(&mut self, frame: &[i16]) -> Vec<SoundDetection> {
        self.frame_idx += 1;
        let mut alerts = Vec::new();
        if frame.is_empty() {
            return alerts;
        }

        let (mean_sq, hf_ratio) = frame_energy(frame);
        let rms = mean_sq.sqrt();

        // 1. Smoke alarm: narrowband energy around 3100–3200 Hz.
        let p_smoke = goertzel_power(frame, 3100.0) + goertzel_power(frame, 3200.0);
        let smoke_ratio = if mean_sq > 1e-8 {
            p_smoke / (2.0 * mean_sq)
        } else {
            0.0
        };
        let smoke_hit = rms > 0.015 && smoke_ratio > 0.42;
        if self.smoke_hist.len() >= 100 {
            self.smoke_hist.pop_front();
        }
        self.smoke_hist.push_back(smoke_hit);
        let smoke_count = self.smoke_hist.iter().filter(|&&b| b).count();
        if smoke_count >= 45 && self.can_alert(0) {
            let conf = ((smoke_count as f32 / 70.0) * (smoke_ratio.min(1.0))).clamp(0.55, 0.99);
            self.mark_alert(0);
            self.smoke_hist.clear();
            alerts.push(SoundDetection {
                kind: "smoke_alarm",
                confidence: conf,
            });
        }

        // 2. Glass break: sharp high-frequency (>4 kHz) broadband spike followed by decay.
        let hf_power = goertzel_power(frame, 4800.0)
            + goertzel_power(frame, 6000.0)
            + goertzel_power(frame, 7200.0);
        let hf_broadband = rms > 0.04 && hf_ratio > 0.65 && hf_power > mean_sq * 0.08;
        if let Some(spike_at) = self.glass_spike_frame {
            let elapsed = self.frame_idx - spike_at;
            if elapsed <= 30 {
                if rms < self.glass_spike_peak * 0.75 && hf_ratio > 0.35 {
                    self.glass_decay_frames += 1;
                }
                if self.glass_decay_frames >= 3 && self.can_alert(1) {
                    let ratio = (self.glass_spike_peak / self.bg_rms.max(0.002)).min(30.0);
                    let conf = (0.55 + (ratio - 5.0).max(0.0) / 50.0).clamp(0.55, 0.96);
                    self.mark_alert(1);
                    self.glass_spike_frame = None;
                    self.glass_decay_frames = 0;
                    alerts.push(SoundDetection {
                        kind: "glass_break",
                        confidence: conf,
                    });
                }
            } else {
                self.glass_spike_frame = None;
                self.glass_decay_frames = 0;
            }
        } else if hf_broadband && rms > self.bg_rms * 5.0 {
            self.glass_spike_frame = Some(self.frame_idx);
            self.glass_spike_peak = rms;
            self.glass_decay_frames = 0;
        }
        // Slow background tracker when not spiking.
        if self.glass_spike_frame.is_none() {
            self.bg_rms = self.bg_rms * 0.98 + rms * 0.02;
        }

        // 3. Dog bark: rhythmic short bursts in 300–1200 Hz.
        let p_bark = goertzel_power(frame, 450.0)
            + goertzel_power(frame, 650.0)
            + goertzel_power(frame, 850.0)
            + goertzel_power(frame, 1050.0);
        let bark_ratio = if mean_sq > 1e-8 {
            p_bark / (2.0 * mean_sq)
        } else {
            0.0
        };
        let bark_active = rms > 0.025 && bark_ratio > 0.45 && smoke_ratio < 0.3;
        if bark_active {
            if !self.bark_in_burst {
                self.bark_in_burst = true;
                self.bark_burst_len = 1;
            } else {
                self.bark_burst_len += 1;
            }
            self.bark_gap_len = 0;
        } else if self.bark_in_burst {
            self.bark_gap_len += 1;
            if self.bark_gap_len >= 4 {
                // Burst ended: 50–350 ms typical bark duration.
                if (5..=35).contains(&self.bark_burst_len) {
                    self.bark_events.push_back(self.frame_idx);
                    while let Some(&front) = self.bark_events.front() {
                        if self.frame_idx.saturating_sub(front) > 250 {
                            self.bark_events.pop_front();
                        } else {
                            break;
                        }
                    }
                    if self.bark_events.len() >= 3 && self.can_alert(2) {
                        self.mark_alert(2);
                        self.bark_events.clear();
                        alerts.push(SoundDetection {
                            kind: "dog_bark",
                            confidence: 0.78,
                        });
                    }
                }
                self.bark_in_burst = false;
                self.bark_burst_len = 0;
            }
        }

        // 4. Baby cry: sustained 400–650 Hz fundamental + 800–1300 Hz harmonic energy.
        let p_cry_f0 = goertzel_power(frame, 450.0)
            + goertzel_power(frame, 550.0)
            + goertzel_power(frame, 620.0);
        let p_cry_h2 = goertzel_power(frame, 900.0) + goertzel_power(frame, 1100.0);
        let cry_ratio = if mean_sq > 1e-8 {
            (p_cry_f0 + 0.6 * p_cry_h2) / (2.0 * mean_sq)
        } else {
            0.0
        };
        let cry_hit = rms > 0.02 && cry_ratio > 0.50 && p_cry_f0 > 0.25 * mean_sq;
        if self.cry_hist.len() >= 150 {
            self.cry_hist.pop_front();
        }
        self.cry_hist.push_back(cry_hit);
        let cry_count = self.cry_hist.iter().filter(|&&b| b).count();
        if cry_count >= 95 && self.can_alert(3) {
            let conf = (cry_count as f32 / 140.0).clamp(0.60, 0.94);
            self.mark_alert(3);
            self.cry_hist.clear();
            alerts.push(SoundDetection {
                kind: "baby_cry",
                confidence: conf,
            });
        }

        // 5. Knocking: three or more short, dull thumps (20-150 ms, little treble) 0.15-0.8 s apart.
        let thump = rms > 0.05 && rms > self.bg_rms * 4.0 && hf_ratio < 0.30;
        if thump {
            self.knock_len += 1;
            self.knock_quiet = 0;
        } else {
            self.knock_quiet += 1;
            // A thump has ended once it has been quiet for 30 ms.
            if self.knock_quiet == 3 && self.knock_len > 0 {
                if (2..=15).contains(&self.knock_len) {
                    let gap_ok = self
                        .knock_times
                        .back()
                        .is_none_or(|&t| (15..=80).contains(&(self.frame_idx - t)));
                    if !gap_ok {
                        self.knock_times.clear();
                    }
                    self.knock_times.push_back(self.frame_idx);
                } else {
                    // Too long for a knock (speech, music): start again.
                    self.knock_times.clear();
                }
                self.knock_len = 0;
            }
        }
        if self
            .knock_times
            .back()
            .is_some_and(|&t| self.frame_idx - t > 80)
        {
            self.knock_times.clear();
        }
        if self.knock_times.len() >= 3 && self.can_alert(4) {
            let conf = (0.55 + 0.1 * self.knock_times.len() as f32).min(0.9);
            self.mark_alert(4);
            self.knock_times.clear();
            alerts.push(SoundDetection {
                kind: "knocking",
                confidence: conf,
            });
        }

        // 6. Loud noise: very loud for most of a second (shouting, a bang with echo, a crash).
        if self.loud_hist.len() >= 100 {
            self.loud_hist.pop_front();
        }
        self.loud_hist.push_back(rms > 0.25);
        let loud_count = self.loud_hist.iter().filter(|&&b| b).count();
        if loud_count >= 60 && self.can_alert(5) {
            self.mark_alert(5);
            self.loud_hist.clear();
            alerts.push(SoundDetection {
                kind: "loud_noise",
                confidence: (loud_count as f32 / 100.0).clamp(0.6, 0.95),
            });
        }

        alerts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_sine(freq_hz: f32, amp: f32, total_samples: usize) -> Vec<i16> {
        (0..total_samples)
            .map(|i| {
                let s = (2.0 * PI * freq_hz * (i as f32) / SAMPLE_RATE).sin() * amp;
                (s * 32_767.0).clamp(-32_768.0, 32_767.0) as i16
            })
            .collect()
    }

    /// `total` samples of silence with a dull 60 ms thump (150 Hz) at each of `starts_ms`.
    fn synth_knocks(starts_ms: &[usize], total: usize) -> Vec<i16> {
        let mut out = vec![0_i16; total];
        for &ms in starts_ms {
            let at = ms * 16;
            for (i, v) in synth_sine(150.0, 0.5, 960).into_iter().enumerate() {
                out[at + i] = v;
            }
        }
        out
    }

    fn kinds(samples: &[i16]) -> Vec<&'static str> {
        let mut sg = SoundGuard::new();
        samples
            .chunks_exact(FRAME_SAMPLES)
            .flat_map(|c| sg.process_frame(c))
            .map(|d| d.kind)
            .collect()
    }

    #[test]
    fn three_knocks_are_knocking_but_one_bump_or_speech_like_sound_is_not() {
        assert_eq!(
            kinds(&synth_knocks(&[500, 850, 1200], 16_000 * 3)),
            ["knocking"]
        );
        assert!(kinds(&synth_knocks(&[500], 16_000 * 3)).is_empty());
        // Two bumps far apart are not a knock on the door.
        assert!(kinds(&synth_knocks(&[300, 1900], 16_000 * 3)).is_empty());
        // A long low hum is not knocking either.
        assert!(!kinds(&synth_sine(150.0, 0.2, 16_000 * 3)).contains(&"knocking"));
    }

    #[test]
    fn a_sustained_very_loud_sound_is_a_loud_noise() {
        assert!(kinds(&synth_sine(700.0, 0.6, 16_000)).contains(&"loud_noise"));
        assert!(!kinds(&synth_sine(700.0, 0.1, 16_000 * 2)).contains(&"loud_noise"));
    }

    #[test]
    fn silence_triggers_nothing() {
        let mut sg = SoundGuard::new();
        let silence = [0_i16; FRAME_SAMPLES];
        for _ in 0..300 {
            assert!(sg.process_frame(&silence).is_empty());
        }
    }

    #[test]
    fn smoke_alarm_tone_detected_and_cooldown_enforced() {
        let mut sg = SoundGuard::new();
        let tone = synth_sine(3150.0, 0.35, FRAME_SAMPLES * 100);
        let mut detections = Vec::new();
        for chunk in tone.chunks_exact(FRAME_SAMPLES) {
            detections.extend(sg.process_frame(chunk));
        }
        assert!(
            detections
                .iter()
                .any(|d| d.kind == "smoke_alarm" && d.confidence >= 0.55),
            "expected smoke_alarm detection, got {detections:?}"
        );

        // Immediate second burst within 30s cooldown must not re-fire.
        let mut during_cooldown = Vec::new();
        for chunk in tone.chunks_exact(FRAME_SAMPLES) {
            during_cooldown.extend(sg.process_frame(chunk));
        }
        assert!(
            !during_cooldown.iter().any(|d| d.kind == "smoke_alarm"),
            "cooldown should suppress immediate re-alert"
        );
    }

    #[test]
    fn glass_break_hf_impulse_with_decay_detected() {
        let mut sg = SoundGuard::new();
        // Prime quiet background (0.2s)
        let quiet = synth_sine(200.0, 0.002, FRAME_SAMPLES * 20);
        for chunk in quiet.chunks_exact(FRAME_SAMPLES) {
            assert!(sg.process_frame(chunk).is_empty());
        }

        // Sharp multi-frequency high-frequency burst + exponential decay over 200 ms.
        let mut alerts = Vec::new();
        for frame_i in 0..20 {
            let decay = (-0.25 * frame_i as f32).exp();
            let mut frame = [0_i16; FRAME_SAMPLES];
            for (j, s) in frame.iter_mut().enumerate() {
                let t = (frame_i * FRAME_SAMPLES + j) as f32 / SAMPLE_RATE;
                let sig = ((2.0 * PI * 4800.0 * t).sin()
                    + 0.9 * (2.0 * PI * 6000.0 * t).sin()
                    + 0.8 * (2.0 * PI * 7200.0 * t).sin())
                    * 0.25
                    * decay;
                *s = (sig * 32_767.0).clamp(-32_768.0, 32_767.0) as i16;
            }
            alerts.extend(sg.process_frame(&frame));
        }
        assert!(
            alerts.iter().any(|d| d.kind == "glass_break"),
            "expected glass_break alert, got {alerts:?}"
        );
    }
}
