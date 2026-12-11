//! Synthesized sounds: the listening chime and alarm fallback tones.

use std::f32::consts::PI;

use super::gate::LocalSound;
use super::player::AudioSink;

pub(super) fn play_mono_samples(sample_rate: u32, samples: &[f32], kind: LocalSound) {
    let Some(sink) = AudioSink::open(kind) else {
        tracing::debug!("no audio output device; skipping tone playback");
        return;
    };
    sink.push_resampled(samples, sample_rate, 1);
    sink.drain();
}

fn synth_tone(sample_rate: u32, freq_hz: f32, dur_ms: u32, amp: f32) -> Vec<f32> {
    let n = (sample_rate as usize * dur_ms as usize) / 1000;
    let fade = (n / 5).max(1);
    (0..n)
        .map(|i| {
            let env = if i < fade {
                0.5 * (1.0 - (PI * i as f32 / fade as f32).cos())
            } else if i >= n - fade {
                0.5 * (1.0 - (PI * (n - 1 - i) as f32 / fade as f32).cos())
            } else {
                1.0
            };
            (2.0 * PI * freq_hz * (i as f32) / sample_rate as f32).sin() * amp * env
        })
        .collect()
}

/// Play a soft two-tone listening chime (523 Hz -> 659 Hz).
pub fn play_chime() {
    let sr = 22_050;
    let mut pcm = synth_tone(sr, 523.25, 95, 0.16);
    pcm.extend(std::iter::repeat_n(0.0, sr as usize / 40)); // 25 ms gap
    pcm.extend(synth_tone(sr, 659.25, 130, 0.16));
    play_mono_samples(sr, &pcm, LocalSound::Chime);
}
