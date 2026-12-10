//! Live music levels for the LED beat glow (#21).
//!
//! A tap on the music player's output keeps the last few thousand samples. About 30 times a
//! second a 1024-point FFT of them is folded into 16 log-spaced bands (60 Hz – 12 kHz), levelled
//! against the recent peak so the glow is lively at any volume, and kept for `levels()`.
//! Nothing is computed while nothing plays. Started by `leds::spawn` only when the LEDs are there.
//! (The on-screen visualizer that also used these levels was removed; see delete/removed-r5/REMOVED.md.)

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const BANDS: usize = 16;
const FFT_SIZE: usize = 1024;
const KEEP: usize = FFT_SIZE * 2;

struct TapBuf {
    mono: VecDeque<f32>,
    rate: u32,
    last_push: Option<Instant>,
}

static TAP_BUF: Mutex<TapBuf> = Mutex::new(TapBuf {
    mono: VecDeque::new(),
    rate: 44_100,
    last_push: None,
});
/// Latest levels, for other parts that follow the music (the LED beat glow, #21).
static LEVELS: Mutex<[f32; BANDS]> = Mutex::new([0.0; BANDS]);

pub fn levels() -> [f32; BANDS] {
    *LEVELS.lock().unwrap()
}

/// In-place radix-2 FFT. `re.len()` must be a power of two.
pub fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f32;
        let (w_re, w_im) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cur_re, mut cur_im) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let t_re = re[b] * cur_re - im[b] * cur_im;
                let t_im = re[b] * cur_im + im[b] * cur_re;
                re[b] = re[a] - t_re;
                im[b] = im[a] - t_im;
                re[a] += t_re;
                im[a] += t_im;
                let next_re = cur_re * w_re - cur_im * w_im;
                cur_im = cur_re * w_im + cur_im * w_re;
                cur_re = next_re;
            }
        }
        len <<= 1;
    }
}

/// Raw band energies (not yet levelled) of `samples` (mono, `FFT_SIZE` long).
pub fn band_energies(samples: &[f32], rate: u32) -> [f32; BANDS] {
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];
    for (i, (dst, s)) in re.iter_mut().zip(samples).enumerate() {
        let hann = 0.5 - 0.5 * (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos();
        *dst = s * hann;
    }
    fft(&mut re, &mut im);

    let hz_per_bin = rate as f32 / FFT_SIZE as f32;
    let (lo, hi) = (60.0f32, 12_000.0f32.min(rate as f32 / 2.0));
    let mut out = [0.0f32; BANDS];
    for (b, slot) in out.iter_mut().enumerate() {
        let f0 = lo * (hi / lo).powf(b as f32 / BANDS as f32);
        let f1 = lo * (hi / lo).powf((b + 1) as f32 / BANDS as f32);
        let first = ((f0 / hz_per_bin).floor() as usize).max(1);
        let last = ((f1 / hz_per_bin).ceil() as usize).clamp(first + 1, FFT_SIZE / 2);
        let mut peak = 0.0f32;
        for k in first..last {
            peak = peak.max(re[k] * re[k] + im[k] * im[k]);
        }
        *slot = peak.sqrt() / (FFT_SIZE as f32 / 4.0);
    }
    out
}

/// Turns raw energies into steady 0..1 levels: automatic gain, quick rise, slow fall.
pub struct Leveller {
    peak: f32,
    shown: [f32; BANDS],
}

impl Default for Leveller {
    fn default() -> Self {
        Self {
            peak: 0.05,
            shown: [0.0; BANDS],
        }
    }
}

impl Leveller {
    pub fn update(&mut self, raw: &[f32; BANDS]) -> [f32; BANDS] {
        let frame_peak = raw.iter().copied().fold(0.0f32, f32::max);
        // The reference follows loud passages at once and forgets them over a few seconds.
        self.peak = if frame_peak > self.peak {
            frame_peak
        } else {
            (self.peak * 0.995).max(0.002)
        };
        for (shown, r) in self.shown.iter_mut().zip(raw) {
            // Square root spreads quiet detail over more of the bar.
            let target = (r / self.peak).clamp(0.0, 1.0).sqrt();
            *shown = if target > *shown {
                target
            } else {
                *shown * 0.82 + target * 0.18
            };
        }
        self.shown
    }

    /// Let the bars fall when the music stops. True while something is still showing.
    pub fn decay(&mut self) -> bool {
        let mut any = false;
        for v in &mut self.shown {
            *v *= 0.75;
            if *v < 0.01 {
                *v = 0.0;
            } else {
                any = true;
            }
        }
        any
    }

    pub fn shown(&self) -> [f32; BANDS] {
        self.shown
    }
}

fn install_tap() {
    geonix_player::set_tap(Some(Arc::new(|samples: &[f32], spec| {
        // Audio callback: never wait for the lock.
        let Ok(mut buf) = TAP_BUF.try_lock() else {
            return;
        };
        let ch = spec.channels.max(1) as usize;
        buf.rate = spec.rate.max(8_000);
        for frame in samples.chunks_exact(ch) {
            buf.mono.push_back(frame.iter().sum::<f32>() / ch as f32);
        }
        let extra = buf.mono.len().saturating_sub(KEEP);
        buf.mono.drain(..extra);
        buf.last_push = Some(Instant::now());
    })));
}

pub fn spawn(rt: &tokio::runtime::Handle) {
    install_tap();
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(33));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut leveller = Leveller::default();
        let mut showing = false;
        let mut window = vec![0.0f32; FFT_SIZE];
        loop {
            ticker.tick().await;
            let fresh = {
                let buf = TAP_BUF.lock().unwrap();
                let live = buf
                    .last_push
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(150));
                if live && buf.mono.len() >= FFT_SIZE {
                    let skip = buf.mono.len() - FFT_SIZE;
                    for (dst, s) in window.iter_mut().zip(buf.mono.iter().skip(skip)) {
                        *dst = *s;
                    }
                    Some(buf.rate)
                } else {
                    None
                }
            };
            let out = match fresh {
                Some(rate) => {
                    showing = true;
                    leveller.update(&band_energies(&window, rate))
                }
                None if showing => {
                    showing = leveller.decay();
                    leveller.shown()
                }
                None => continue,
            };
            *LEVELS.lock().unwrap() = out;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, amp: f32) -> Vec<f32> {
        (0..FFT_SIZE)
            .map(|i| (2.0 * PI * freq * i as f32 / rate as f32).sin() * amp)
            .collect()
    }

    fn loudest(bands: &[f32; BANDS]) -> usize {
        (0..BANDS)
            .max_by(|a, b| bands[*a].total_cmp(&bands[*b]))
            .unwrap()
    }

    #[test]
    fn fft_finds_a_pure_tone() {
        let mut re: Vec<f32> = (0..64)
            .map(|i| (2.0 * PI * 5.0 * i as f32 / 64.0).cos())
            .collect();
        let mut im = vec![0.0f32; 64];
        fft(&mut re, &mut im);
        let mags: Vec<f32> = re
            .iter()
            .zip(&im)
            .map(|(r, i)| (r * r + i * i).sqrt())
            .collect();
        assert!((mags[5] - 32.0).abs() < 0.01);
        assert!(mags
            .iter()
            .enumerate()
            .all(|(k, m)| k == 5 || k == 59 || *m < 0.01));
    }

    #[test]
    fn tones_land_in_rising_bands_and_silence_is_flat() {
        let low = loudest(&band_energies(&sine(100.0, 44_100, 0.5), 44_100));
        let mid = loudest(&band_energies(&sine(1_000.0, 44_100, 0.5), 44_100));
        let high = loudest(&band_energies(&sine(8_000.0, 44_100, 0.5), 44_100));
        assert!(low < mid && mid < high, "{low} {mid} {high}");
        assert!(low <= 2 && high >= 13);
        assert!(band_energies(&[0.0; FFT_SIZE], 44_100)
            .iter()
            .all(|v| *v == 0.0));
    }

    #[test]
    fn levels_stay_in_range_follow_volume_and_fall_back_to_zero() {
        let mut lv = Leveller::default();
        let loud = band_energies(&sine(1_000.0, 44_100, 0.8), 44_100);
        let quiet = band_energies(&sine(1_000.0, 44_100, 0.01), 44_100);
        let band = loudest(&loud);
        let out = lv.update(&loud);
        assert!(out.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(out[band] > 0.95);

        // Much quieter music still fills the bar once the reference has settled.
        let mut out = out;
        for _ in 0..2_000 {
            out = lv.update(&quiet);
        }
        assert!(out[band] > 0.9, "quiet level {}", out[band]);

        let mut steps = 0;
        while lv.decay() {
            steps += 1;
            assert!(steps < 100);
        }
        assert!(lv.shown().iter().all(|v| *v == 0.0));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn playing_audio_shows_up_as_band_levels() {
        let dir = std::env::temp_dir().join(format!("homepot-spectrum-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = crate::bus::Bus::new();
        let st = crate::services::ServiceState::new_for_test(
            bus.clone(),
            Arc::new(crate::config::Config::default()),
            dir.clone(),
        );
        spawn(&tokio::runtime::Handle::current());
        st.music
            .play_sleep_sound(crate::services::music::SleepSoundKind::BrownNoise, None)
            .unwrap();

        let got = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let levels = levels();
                if levels.iter().any(|v| *v > 0.2) {
                    return levels;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("band levels while audio plays");
        assert!(got.iter().all(|v| (0.0..=1.0).contains(v)));
        st.music.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
