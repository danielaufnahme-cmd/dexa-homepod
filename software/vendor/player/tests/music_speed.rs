//! Music speed on the null sink. One test function: the speed is process-wide.

mod common;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use common::*;
use geonix_player::decode::TrackDecoder;
use geonix_player::{set_music_speed, NullBackend, Player, PlayerEvent, PlayerOptions, Source};

fn wait_ended(rx: &Receiver<PlayerEvent>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(PlayerEvent::Ended) => return,
            Ok(PlayerEvent::Error(e)) => panic!("{e}"),
            Ok(_) => {}
            Err(_) => panic!("timeout waiting for Ended"),
        }
    }
}

/// Plays the whole file at the current music speed and returns what the device received.
fn play_capture(f: &std::path::Path) -> (Vec<f32>, f64) {
    let backend = NullBackend::with_speed(4.0).capture();
    let stats = backend.stats();
    let (p, rx) = Player::with_options(PlayerOptions::null(backend));
    p.load(Source::file(f), true);
    wait_ended(&rx);
    let pos = p.position();
    let cap = stats.capture.lock().unwrap().take().unwrap();
    (cap, pos)
}

#[test]
fn speed_one_is_bit_exact_and_other_speeds_scale_length() {
    let dir = temp_dir("m-speed");
    let f = make_set(&dir, "t", 3.0, sine(440.0, 0.5), &["wav"]).remove(0);

    // Reference: the decoder output as is.
    let mut dec = TrackDecoder::open(&Source::file(&f)).unwrap();
    let mut reference = Vec::new();
    while dec.next_chunk(&mut reference).unwrap() {}
    assert_eq!(dec.channels, 2);

    set_music_speed(1.0);
    let (cap, pos) = play_capture(&f);
    assert_eq!(cap.len(), reference.len());
    assert!(
        cap.iter()
            .zip(&reference)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "speed 1.0 changed samples"
    );
    assert!((pos - 3.0).abs() < 1e-6);

    for speed in [0.75f32, 1.5, 2.0] {
        set_music_speed(speed);
        let (cap, pos) = play_capture(&f);
        let expect = reference.len() as f32 / speed;
        let err = (cap.len() as f32 - expect).abs() / expect;
        assert!(err < 0.03, "speed {speed}: {} vs {expect}", cap.len());
        // Position is reported in track time, not device time.
        assert!((pos - 3.0).abs() < 0.05, "speed {speed}: position {pos}");
    }
    set_music_speed(1.0);
}
