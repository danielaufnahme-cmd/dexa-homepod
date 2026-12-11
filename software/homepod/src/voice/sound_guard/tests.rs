//! Tests of `sound_guard`.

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
