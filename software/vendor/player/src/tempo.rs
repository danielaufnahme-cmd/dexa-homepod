//! Pitch-preserving tempo change (0.75x to 2.0x) for the music path: a streaming WSOLA time-stretcher.
//!
//! Same algorithm as `homepot::services::stretch` (25 ms Hann frames, 50 % overlap, +-10 ms alignment
//! search by cross-correlation on a mono mix), but fed chunk by chunk and for any channel count. Speed 1.0
//! never reaches this code: the engine skips it, so normal playback is bit-exact.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicU32, Ordering};

pub const MIN_SPEED: f32 = 0.75;
pub const MAX_SPEED: f32 = 2.0;

static SPEED: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0

/// Clamp to 0.75..=2.0 and round to 0.05 steps; NaN becomes 1.0.
pub fn clamp_speed(s: f32) -> f32 {
    if !s.is_finite() {
        return 1.0;
    }
    ((s.clamp(MIN_SPEED, MAX_SPEED) * 20.0).round() / 20.0).clamp(MIN_SPEED, MAX_SPEED)
}

/// Process-wide music speed (the engine picks changes up within ~100 ms). 1.0 = untouched audio.
pub fn set_speed(speed: f32) {
    SPEED.store(clamp_speed(speed).to_bits(), Ordering::Relaxed);
}

pub fn speed() -> f32 {
    f32::from_bits(SPEED.load(Ordering::Relaxed))
}

/// Streaming WSOLA for interleaved f32.
pub(crate) struct Tempo {
    ch: usize,
    n: usize,
    hs: usize,
    tol: usize,
    ha: f64,
    window: Vec<f32>,
    /// Input kept from absolute frame `base` on (interleaved) and its mono mix.
    inp: Vec<f32>,
    mono: Vec<f32>,
    base: usize,
    k: u64,
    prev_start: usize,
    /// Overlap-add accumulator for the current frame (n frames interleaved) and its window sum.
    acc: Vec<f32>,
    norm: Vec<f32>,
    started: bool,
}

impl Tempo {
    pub fn new(rate: u32, channels: usize, speed: f32) -> Self {
        let ch = channels.max(1);
        let n = ((rate as usize * 25) / 1000).max(64) & !1;
        let hs = n / 2;
        Tempo {
            ch,
            n,
            hs,
            tol: (rate as usize * 10) / 1000,
            ha: hs as f64 * clamp_speed(speed) as f64,
            window: (0..n)
                .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos())
                .collect(),
            inp: Vec::new(),
            mono: Vec::new(),
            base: 0,
            k: 0,
            prev_start: 0,
            acc: vec![0.0; n * ch],
            norm: vec![0.0; n],
            started: false,
        }
    }

    /// Feed interleaved samples, append the finished output to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.ch;
        self.inp.extend_from_slice(input);
        for f in input.chunks_exact(ch) {
            self.mono.push(f.iter().sum::<f32>() / ch as f32);
        }
        let (n, hs) = (self.n, self.hs);
        loop {
            let avail = self.base + self.mono.len();
            let start = if self.k == 0 {
                if avail < n {
                    break;
                }
                0
            } else {
                let nominal = (self.k as f64 * self.ha) as usize;
                let need = (nominal + self.tol + n).max(self.prev_start + hs + n);
                if avail < need {
                    break;
                }
                self.best_offset(nominal)
            };
            let rel = start - self.base;
            for i in 0..n {
                let w = self.window[i];
                self.norm[i] += w;
                for c in 0..ch {
                    self.acc[i * ch + c] += self.inp[(rel + i) * ch + c] * w;
                }
            }
            self.emit(hs, out);
            self.started = true;
            self.prev_start = start;
            self.k += 1;
            // Drop input nothing will look at again.
            let next_lo = ((self.k as f64 * self.ha) as usize).saturating_sub(self.tol);
            let keep = (self.prev_start + hs).min(next_lo);
            if keep > self.base {
                let d = keep - self.base;
                self.inp.drain(..d * ch);
                self.mono.drain(..d);
                self.base = keep;
            }
        }
    }

    /// End of track: emit the overlap tail still held back.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.started {
            let hs = self.hs;
            self.emit(hs, out);
        }
        self.inp.clear();
        self.mono.clear();
        self.started = false;
    }

    /// Output the first `count` frames of the accumulator (normalised) and shift the rest down.
    fn emit(&mut self, count: usize, out: &mut Vec<f32>) {
        let ch = self.ch;
        for i in 0..count {
            let w = self.norm[i];
            for c in 0..ch {
                let v = self.acc[i * ch + c];
                out.push(if w > 1e-3 { v / w } else { v });
            }
        }
        self.acc.copy_within(count * ch.., 0);
        self.norm.copy_within(count.., 0);
        let (al, nl) = (self.acc.len(), self.norm.len());
        self.acc[al - count * ch..].fill(0.0);
        self.norm[nl - count..].fill(0.0);
    }

    fn best_offset(&self, nominal: usize) -> usize {
        let n = self.n;
        let end = self.base + self.mono.len();
        let max_start = end - n;
        let lo = nominal
            .saturating_sub(self.tol)
            .max(self.base)
            .min(max_start);
        let hi = (nominal + self.tol).min(max_start);
        let tpl_at = self.prev_start + self.hs;
        if lo >= hi || tpl_at + n > end {
            return nominal.clamp(self.base, max_start);
        }
        let tpl = &self.mono[tpl_at - self.base..tpl_at - self.base + n];
        let mut best = (f32::MIN, nominal.clamp(self.base, max_start));
        let mut cand = lo;
        while cand <= hi {
            let seg = &self.mono[cand - self.base..cand - self.base + n];
            let (mut dot, mut energy) = (0.0f32, 1e-9f32);
            let mut i = 0;
            while i < n {
                dot += tpl[i] * seg[i];
                energy += seg[i] * seg[i];
                i += 4;
            }
            let score = dot / energy.sqrt();
            if score > best.0 {
                best = (score, cand);
            }
            cand += 2;
        }
        best.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, ch: usize, secs: f32, hz: f32) -> Vec<f32> {
        let frames = (rate as f32 * secs) as usize;
        (0..frames)
            .flat_map(|i| {
                (0..ch).map(move |_| 0.5 * (2.0 * PI * hz * i as f32 / rate as f32).sin())
            })
            .collect()
    }

    fn run(input: &[f32], rate: u32, ch: usize, speed: f32, chunk: usize) -> Vec<f32> {
        let mut t = Tempo::new(rate, ch, speed);
        let mut out = Vec::new();
        for c in input.chunks(chunk * ch) {
            t.process(c, &mut out);
        }
        t.finish(&mut out);
        out
    }

    #[test]
    fn speed_clamps_and_defaults_to_one() {
        assert_eq!(speed(), 1.0);
        assert_eq!(clamp_speed(5.0), 2.0);
        assert_eq!(clamp_speed(0.1), 0.75);
        assert_eq!(clamp_speed(f32::NAN), 1.0);
    }

    #[test]
    fn output_length_follows_speed() {
        let rate = 44100;
        let input = sine(rate, 2, 4.0, 440.0);
        for speed in [0.75f32, 1.25, 1.5, 2.0] {
            let out = run(&input, rate, 2, speed, 4096);
            let expect = input.len() as f32 / speed;
            let err = (out.len() as f32 - expect).abs() / expect;
            assert!(
                err < 0.03,
                "speed {speed}: {} vs {expect} ({err})",
                out.len()
            );
            assert_eq!(out.len() % 2, 0);
        }
    }

    #[test]
    fn chunking_does_not_change_output() {
        let input = sine(44100, 2, 1.5, 330.0);
        assert_eq!(
            run(&input, 44100, 2, 1.5, 1000),
            run(&input, 44100, 2, 1.5, 7777)
        );
    }

    #[test]
    fn pitch_is_kept() {
        let rate = 44100;
        let out = run(&sine(rate, 1, 3.0, 440.0), rate, 1, 1.5, 4096);
        let crossings = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32;
        let hz = crossings / (out.len() as f32 / rate as f32);
        assert!((hz - 440.0).abs() < 15.0, "{hz}");
    }
}
