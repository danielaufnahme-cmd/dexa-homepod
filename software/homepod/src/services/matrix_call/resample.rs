//! Streaming polyphase resampler between the call's 48 kHz and the voice pipeline's rates.

use std::collections::VecDeque;

/// Streaming rational resampler (`up`/`down`), windowed-sinc polyphase FIR. Mono, i16 in and out.
pub struct Resampler {
    up: usize,
    down: usize,
    /// Taps per phase.
    k: usize,
    h: Vec<f32>,
    buf: VecDeque<f32>,
    /// Input index of `buf[0]`.
    base: u64,
    /// Up-sampled index of the next output sample.
    next_u: u64,
}

pub(super) fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

impl Resampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        let g = gcd(from_hz as usize, to_hz as usize).max(1);
        let (up, down) = (to_hz as usize / g, from_hz as usize / g);
        let k = 32 * up.max(down) / up + 1;
        let n = up * k;
        let fc = 0.45 / up.max(down) as f64; // cycles per up-sampled sample, a little under the lower Nyquist
        let mid = (n - 1) as f64 / 2.0;
        let h = (0..n)
            .map(|i| {
                let x = i as f64 - mid;
                let sinc = if x.abs() < 1e-9 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x)
                };
                let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos()
                    + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
                (sinc * w * up as f64) as f32
            })
            .collect();
        Self {
            up,
            down,
            k,
            h,
            buf: VecDeque::new(),
            base: 0,
            next_u: 0,
        }
    }

    pub fn process(&mut self, input: &[i16], out: &mut Vec<i16>) {
        self.buf.extend(input.iter().map(|&s| s as f32));
        let end = self.base + self.buf.len() as u64; // one past the last input index
        let (up, k) = (self.up as u64, self.k as u64);
        while self.next_u / up < end {
            let u = self.next_u;
            let last = u / up;
            let mut acc = 0.0f32;
            for j in 0..k {
                let Some(i) = last.checked_sub(j) else { break };
                if i < self.base {
                    break;
                }
                let tap = (u - i * up) as usize;
                if tap >= self.h.len() {
                    break;
                }
                acc += self.h[tap] * self.buf[(i - self.base) as usize];
            }
            out.push(acc.round().clamp(-32768.0, 32767.0) as i16);
            self.next_u += self.down as u64;
        }
        // Keep the last `k` inputs the next output still needs.
        let need_from = (self.next_u / up).saturating_sub(k - 1);
        while self.base < need_from && !self.buf.is_empty() {
            self.buf.pop_front();
            self.base += 1;
        }
    }

    /// Resample a whole clip (the filter tail is flushed with silence).
    pub fn convert(from_hz: u32, to_hz: u32, input: &[i16]) -> Vec<i16> {
        if from_hz == to_hz {
            return input.to_vec();
        }
        let mut r = Resampler::new(from_hz, to_hz);
        let mut out =
            Vec::with_capacity(input.len() * to_hz as usize / from_hz.max(1) as usize + 64);
        r.process(input, &mut out);
        r.process(&vec![0; r.k], &mut out);
        out
    }
}
