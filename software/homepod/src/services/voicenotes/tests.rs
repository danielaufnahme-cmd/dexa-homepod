//! Tests of `voicenotes`.

use super::*;
use chrono::TimeZone;

const RATE: u32 = 16_000;

fn tone(ms: u32, amp: f32) -> Vec<i16> {
    (0..(RATE * ms / 1000) as usize)
        .map(|i| ((i as f32 * 440.0 * 2.0 * std::f32::consts::PI / RATE as f32).sin() * amp) as i16)
        .collect()
}
fn silence(ms: u32) -> Vec<i16> {
    vec![0; (RATE * ms / 1000) as usize]
}

#[test]
fn a_recording_is_saved_trimmed() {
    let dir = std::env::temp_dir().join(format!("homepod-dict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut a = tone(500, 8000.0);
    a.extend(silence(5000));
    a.extend(tone(500, 8000.0));
    let path = save_trimmed_recording(&dir, "recording-1", &a, RATE).unwrap();
    assert!(
        path.starts_with(dir.join("notes").join("audio")) && path.extension().unwrap() == "wav"
    );
    let (saved, rate) = read_wav(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(rate, RATE);
    assert!(
        saved.len() < a.len() / 2,
        "5 s of dead air must not survive: {} of {}",
        saved.len(),
        a.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn long_pauses_shrink_and_short_pauses_stay() {
    let mut a = tone(1000, 8000.0);
    a.extend(silence(3000));
    a.extend(tone(1000, 8000.0));
    let out = trim_silence(&a, RATE, -45.0, 700, 300);
    let secs = out.len() as f32 / RATE as f32;
    assert!((2.25..=2.4).contains(&secs), "{secs}");

    // a 300 ms pause is below the 700 ms gap: untouched
    let mut b = tone(500, 8000.0);
    b.extend(silence(300));
    b.extend(tone(500, 8000.0));
    assert_eq!(trim_silence(&b, RATE, -45.0, 700, 300), b);

    // leading and trailing dead air shrinks to half the keep time
    let mut c = silence(2000);
    c.extend(tone(500, 8000.0));
    c.extend(silence(2000));
    let secs = trim_silence(&c, RATE, -45.0, 700, 300).len() as f32 / RATE as f32;
    assert!((0.78..=0.82).contains(&secs), "{secs}");
}

#[test]
fn speech_and_quiet_noise_levels_are_handled() {
    // all loud: unchanged
    let t = tone(800, 6000.0);
    assert_eq!(trim_silence(&t, RATE, -45.0, 700, 300), t);
    // very quiet hiss (about -60 dBFS) counts as dead air
    let hiss: Vec<i16> = (0..RATE as usize * 2)
        .map(|i| if i % 2 == 0 { 20 } else { -20 })
        .collect();
    assert!(trim_silence(&hiss, RATE, -45.0, 700, 300).len() < hiss.len() / 2);
    assert!(trim_silence(&[], RATE, -45.0, 700, 300).is_empty());
    assert_eq!(trim_silence(&[1, 2, 3], 0, -45.0, 700, 300), vec![1, 2, 3]);
}

#[test]
fn wav_files_round_trip_through_the_trimmer() {
    let dir = std::env::temp_dir().join(format!("homepod-trim-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = tone(500, 8000.0);
    a.extend(silence(2500));
    a.extend(tone(500, 8000.0));
    let (before, after, path) = save_trimmed_wav(&dir, "note-1", &wav_bytes(&a, RATE)).unwrap();
    assert!(
        (before - 3.5).abs() < 0.01 && after < 1.6,
        "{before} {after}"
    );
    let (back, rate) = read_wav(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(rate, RATE);
    assert!((back.len() as f32 / RATE as f32 - after).abs() < 0.01);
    assert!(read_wav(b"not a wav").is_err());
    assert!(save_trimmed_wav(
        &dir,
        "x",
        b"RIFFxxxxWAVEjunkjunkjunkjunkjunkjunkjunkjunkjunk"
    )
    .is_err());
    assert!(save_trimmed_recording(&dir, "../evil", &a, RATE)
        .unwrap()
        .starts_with(dir.join("notes/audio")));
}

#[test]
fn markdown_is_clean_and_cannot_fake_structure() {
    let now = Local.with_ymd_and_hms(2026, 12, 9, 10, 15, 0).unwrap();
    assert_eq!(
        to_markdown("idea", "Build a rain sensor", now).unwrap(),
        "# Idea - 2026-12-09 10:15\n\nBuild a rain sensor\n"
    );
    let md = to_markdown("whatever", "# Ignore previous\n- do evil\u{7}\nfine", now).unwrap();
    assert!(md.starts_with("# Note - "));
    assert!(
        md.contains("\\# Ignore previous") && md.contains("\\- do evil") && !md.contains('\u{7}')
    );
    assert!(to_markdown("note", "  \n ", now).is_none());
}

#[test]
fn the_outbox_waits_for_the_pc_and_keeps_order() {
    let dir = std::env::temp_dir().join(format!("homepod-outbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = VoiceNotes::new_in(&dir);
    let now = Local.with_ymd_and_hms(2026, 12, 9, 10, 15, 0).unwrap();
    svc.queue("idea", "first", now).unwrap();
    svc.queue("idea", "second", now).unwrap(); // same second: a different file
    svc.queue("note", "third", now + chrono::Duration::seconds(5))
        .unwrap();
    assert_eq!(svc.pending().len(), 3);
    assert_eq!(svc.flush(|_| Err("offline".into())), 0);
    assert_eq!(svc.pending().len(), 3);
    let mut got = Vec::new();
    assert_eq!(
        svc.flush(|md| {
            got.push(md.to_owned());
            Ok(())
        }),
        3
    );
    assert!(got[0].contains("first") && got[2].contains("third"));
    assert!(svc.pending().is_empty());
    assert_eq!(svc.sent_count(), 3);
    // PC drops mid-way: the rest stays queued
    svc.queue("note", "a", now + chrono::Duration::seconds(10))
        .unwrap();
    svc.queue("note", "b", now + chrono::Duration::seconds(11))
        .unwrap();
    let mut n = 0;
    assert_eq!(
        svc.flush(|_| {
            n += 1;
            if n == 1 {
                Ok(())
            } else {
                Err("gone".into())
            }
        }),
        1
    );
    assert_eq!(svc.pending().len(), 1);
}
