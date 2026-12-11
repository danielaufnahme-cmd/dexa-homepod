//! Tests of `leds`.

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
        &std::env::temp_dir().join(format!("homepod-leds-li-{}", std::process::id())),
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
    let dir = std::env::temp_dir().join(format!("homepod-leds-{}", std::process::id()));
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
