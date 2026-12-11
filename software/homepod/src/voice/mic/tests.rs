use super::*;

#[test]
fn resampler_48k_stereo_to_16k_mono_frame_count() {
    let mut r = MonoResampler::new(48_000, 2);
    // 48000 Hz * 0.1s * 2 ch = 9600 interleaved samples -> ~10 frames of 160 samples at 16 kHz.
    let input = vec![0.25_f32; 9_600];
    let mut frames = Vec::new();
    r.push_f32(&input, |f| frames.push(f));
    assert!(
        (9..=10).contains(&frames.len()),
        "got {} frames",
        frames.len()
    );
    assert!(frames[0].iter().all(|&s| (s - 8_192).abs() < 32));
}

#[test]
fn vad_captures_preroll_speech_and_stops_on_hangover() {
    let mut vad = VadRecorder::new(400.0);
    let quiet = [10_i16; FRAME_SAMPLES];
    let speech = [2_000_i16; FRAME_SAMPLES];

    // 15 quiet frames -> buffered in preroll
    for _ in 0..15 {
        assert!(vad.push(&quiet).is_none());
    }
    // 20 speech frames -> triggers onset (keeps 15 preroll + remaining speech)
    for _ in 0..20 {
        assert!(vad.push(&speech).is_none());
    }
    // 110 silent frames -> finishes at hangover
    let mut result = None;
    for _ in 0..115 {
        if let Some(pcm) = vad.push(&quiet) {
            result = Some(pcm);
            break;
        }
    }
    let pcm = result.expect("expected VAD to finish after silence hangover");
    assert!(pcm.len() >= (15 + 20 + SILENCE_HANGOVER_FRAMES - 3) * FRAME_SAMPLES);
}

#[test]
fn vad_times_out_on_pure_silence() {
    let mut vad = VadRecorder::new(400.0);
    let quiet = [0_i16; FRAME_SAMPLES];
    let mut done = None;
    for _ in 0..ONSET_TIMEOUT_FRAMES {
        if let Some(pcm) = vad.push(&quiet) {
            done = Some(pcm);
            break;
        }
    }
    assert_eq!(done, Some(Vec::new()));
}
