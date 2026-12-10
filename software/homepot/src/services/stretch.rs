//! Pitch-preserving speed change (0.75x to 2.0x) for speech: a WSOLA time-stretcher on mono PCM.
//!
//! WSOLA = waveform-similarity overlap-add. The input is cut into 50 %-overlapping Hann-windowed
//! frames. Frame `k` is taken near input position `k * hop * speed` (that is what changes the
//! speed), but shifted by up to +-10 ms to the place that continues the previous frame best
//! (highest cross-correlation), so the waves line up and the pitch stays where it was.
//!
//! The vendor player owns the music pipeline and exposes no tempo control, so this module works on
//! PCM the app itself holds (meeting recordings) and is exported for anything else with samples.

use std::f32::consts::PI;

pub const MIN_SPEED: f32 = 0.75;
pub const MAX_SPEED: f32 = 2.0;
pub const STEP: f32 = 0.05;

/// Clamp to 0.75..=2.0 and round to the nearest 0.05 step. NaN becomes 1.0.
pub fn clamp_speed(speed: f32) -> f32 {
    if !speed.is_finite() {
        return 1.0;
    }
    let s = speed.clamp(MIN_SPEED, MAX_SPEED);
    ((s / STEP).round() * STEP).clamp(MIN_SPEED, MAX_SPEED)
}

/// One knob / button step up or down (`steps` of 0.05), clamped.
pub fn step_speed(current: f32, steps: i32) -> f32 {
    clamp_speed(clamp_speed(current) + steps as f32 * STEP)
}

/// Stretch `samples` (mono, `rate` Hz) so that they play `speed` times faster at the same pitch.
/// The output has about `samples.len() / speed` samples. `speed` is clamped to 0.75..=2.0.
pub fn stretch(samples: &[f32], rate: u32, speed: f32) -> Vec<f32> {
    let speed = clamp_speed(speed);
    if (speed - 1.0).abs() < 1e-6 || samples.is_empty() {
        return samples.to_vec();
    }
    // 25 ms frames, 50 % overlap, +-10 ms search.
    let n = ((rate as usize * 25) / 1000).max(64) & !1;
    let hs = n / 2;
    let tol = (rate as usize * 10) / 1000;
    let ha = hs as f32 * speed;
    if samples.len() < n * 2 {
        // Too short for overlap-add: plain resample would shift pitch, so return it unchanged.
        return samples.to_vec();
    }
    let window: Vec<f32> = (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos())
        .collect();
    let out_len = (samples.len() as f32 / speed) as usize;
    let mut out = vec![0.0f32; out_len + n];
    let mut norm = vec![0.0f32; out_len + n];

    let mut prev_start = 0usize; // where the previous frame was taken from
    let mut k = 0usize;
    loop {
        let out_pos = k * hs;
        if out_pos >= out_len {
            break;
        }
        let nominal = (k as f32 * ha) as isize;
        let start = if k == 0 {
            0
        } else {
            best_offset(samples, nominal, prev_start + hs, n, tol)
        };
        if start + n > samples.len() {
            // Tail shorter than a frame: take what is left, zero padded.
            let avail = samples.len().saturating_sub(start);
            for i in 0..avail.min(n) {
                out[out_pos + i] += samples[start + i] * window[i];
                norm[out_pos + i] += window[i];
            }
            break;
        }
        for i in 0..n {
            out[out_pos + i] += samples[start + i] * window[i];
            norm[out_pos + i] += window[i];
        }
        prev_start = start;
        k += 1;
    }
    for (o, w) in out.iter_mut().zip(&norm) {
        if *w > 1e-3 {
            *o /= *w;
        }
    }
    out.truncate(out_len);
    out
}

/// The start in `samples` near `nominal` (+-`tol`) whose next `n` samples look most like the
/// natural continuation of the previous frame (`template_at`).
fn best_offset(samples: &[f32], nominal: isize, template_at: usize, n: usize, tol: usize) -> usize {
    let max_start = samples.len().saturating_sub(n) as isize;
    let lo = (nominal - tol as isize).clamp(0, max_start);
    let hi = (nominal + tol as isize).clamp(0, max_start);
    if template_at + n > samples.len() || lo >= hi {
        return nominal.clamp(0, max_start) as usize;
    }
    let tpl = &samples[template_at..template_at + n];
    let mut best = (f32::MIN, nominal.clamp(0, max_start) as usize);
    let mut cand = lo;
    while cand <= hi {
        let seg = &samples[cand as usize..cand as usize + n];
        // Every 4th sample is enough to find the alignment (and keeps the Pi cool).
        let mut dot = 0.0f32;
        let mut energy = 1e-9f32;
        let mut i = 0;
        while i < n {
            dot += tpl[i] * seg[i];
            energy += seg[i] * seg[i];
            i += 4;
        }
        let score = dot / energy.sqrt();
        if score > best.0 {
            best = (score, cand as usize);
        }
        cand += 2;
    }
    best.1
}

/// 16-bit little-endian PCM bytes to f32 samples.
pub fn pcm16_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect()
}

/// A mono 16-bit WAV file from f32 samples.
pub fn wav_mono16(rate: u32, samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() as u32 * 2;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| (2.0 * PI * hz * i as f32 / rate as f32).sin() * 0.5)
            .collect()
    }

    /// Dominant frequency by counting rising zero crossings.
    fn freq(x: &[f32], rate: u32) -> f32 {
        let crossings = x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        crossings as f32 * rate as f32 / x.len() as f32
    }

    #[test]
    fn speed_is_clamped_and_stepped() {
        assert_eq!(clamp_speed(0.1), 0.75);
        assert_eq!(clamp_speed(9.0), 2.0);
        assert_eq!(clamp_speed(f32::NAN), 1.0);
        assert!((clamp_speed(1.27) - 1.25).abs() < 1e-5);
        assert!((clamp_speed(1.28) - 1.30).abs() < 1e-5);
        assert!((step_speed(1.0, 3) - 1.15).abs() < 1e-5);
        assert_eq!(step_speed(2.0, 1), 2.0);
        assert_eq!(step_speed(0.75, -4), 0.75);
    }

    #[test]
    fn length_follows_the_speed() {
        let rate = 16_000;
        let x = sine(rate, 220.0, 4.0);
        for speed in [0.75f32, 1.25, 1.5, 2.0] {
            let y = stretch(&x, rate, speed);
            let ratio = x.len() as f32 / y.len() as f32;
            assert!((ratio - speed).abs() < 0.02, "speed {speed}: ratio {ratio}");
        }
        assert_eq!(stretch(&x, rate, 1.0).len(), x.len());
    }

    #[test]
    fn pitch_is_preserved() {
        let rate = 16_000;
        let x = sine(rate, 220.0, 4.0);
        for speed in [0.75f32, 1.5, 2.0] {
            let y = stretch(&x, rate, speed);
            // Skip the first and last frames, where the overlap is not complete.
            let mid = &y[rate as usize / 4..y.len() - rate as usize / 4];
            let f = freq(mid, rate);
            assert!((f - 220.0).abs() < 4.0, "speed {speed}: {f} Hz");
            let peak = mid.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.4 && peak < 0.6, "level kept: {peak}");
        }
    }

    #[test]
    fn short_and_empty_input_are_safe() {
        assert!(stretch(&[], 16_000, 1.5).is_empty());
        assert_eq!(stretch(&[0.1; 10], 16_000, 1.5).len(), 10);
    }

    #[test]
    fn wav_round_trip() {
        let x = sine(16_000, 440.0, 0.1);
        let wav = wav_mono16(16_000, &x);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + x.len() * 2);
        let back = pcm16_to_f32(&wav[44..]);
        assert!(back.iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}
