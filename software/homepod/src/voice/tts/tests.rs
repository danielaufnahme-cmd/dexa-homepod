use std::f32::consts::PI;

use super::eq::apply_eq;
use super::profile::{current_eq_preset, set_eq_preset, EqPreset};

fn rms(samples: &[f32]) -> f32 {
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn sine_wave(sr: u32, freq_hz: f32, len: usize, amp: f32) -> Vec<f32> {
    (0..len)
        .map(|i| (2.0 * PI * freq_hz * i as f32 / sr as f32).sin() * amp)
        .collect()
}

#[test]
fn eq_preset_global_atomic_round_trip() {
    let prev = current_eq_preset();
    for preset in [
        EqPreset::Normal,
        EqPreset::Bass,
        EqPreset::Voice,
        EqPreset::LateNight,
    ] {
        set_eq_preset(preset);
        assert_eq!(current_eq_preset(), preset);
    }
    set_eq_preset(prev);
}

#[test]
fn apply_eq_presets_behave_as_designed() {
    let sr = 22_050;
    let len = 4_096;

    // Normal is pass-through.
    let orig = sine_wave(sr, 440.0, len, 0.25);
    let mut normal = orig.clone();
    apply_eq(&mut normal, sr, EqPreset::Normal);
    assert_eq!(normal, orig);

    // Bass boosts 80 Hz noticeably while leaving 3 kHz near unity.
    let low_base = sine_wave(sr, 80.0, len, 0.2);
    let mut low_bass = low_base.clone();
    apply_eq(&mut low_bass, sr, EqPreset::Bass);
    assert!(rms(&low_bass[len / 2..]) > rms(&low_base[len / 2..]) * 1.25);

    let high_base = sine_wave(sr, 3000.0, len, 0.2);
    let mut high_bass = high_base.clone();
    apply_eq(&mut high_bass, sr, EqPreset::Bass);
    let bass_high_ratio = rms(&high_bass[len / 2..]) / rms(&high_base[len / 2..]);
    assert!((bass_high_ratio - 1.0).abs() < 0.08);

    // Voice attenuates 60 Hz rumble and boosts 3 kHz presence.
    let mut low_voice = sine_wave(sr, 60.0, len, 0.2);
    apply_eq(&mut low_voice, sr, EqPreset::Voice);
    assert!(rms(&low_voice[len / 2..]) < rms(&low_base[len / 2..]) * 0.65);

    let mut high_voice = high_base.clone();
    apply_eq(&mut high_voice, sr, EqPreset::Voice);
    assert!(rms(&high_voice[len / 2..]) > rms(&high_base[len / 2..]) * 1.2);

    // LateNight compresses loud peaks and limits within [-1.0, 1.0].
    let loud_orig = sine_wave(sr, 1000.0, len, 0.7);
    let mut late_loud = loud_orig.clone();
    apply_eq(&mut late_loud, sr, EqPreset::LateNight);
    assert!(late_loud.iter().all(|&s| s.is_finite() && s.abs() <= 1.0));
    assert!(rms(&late_loud[len / 2..]) < rms(&loud_orig[len / 2..]));
}
