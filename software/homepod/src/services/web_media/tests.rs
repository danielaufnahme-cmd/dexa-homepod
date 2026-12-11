//! Tests of `web_media`.

use super::*;

#[test]
fn meeting_audio_is_joined() {
    let dir = std::env::temp_dir().join(format!("homepod-webmedia-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("chunks")).unwrap();
    let tone: Vec<f32> = (0..32_000).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
    for n in 1..=2 {
        std::fs::write(
            dir.join("chunks").join(format!("chunk_{n:04}.wav")),
            stretch::wav_mono16(16_000, &tone),
        )
        .unwrap();
    }
    let joined = meeting_wav(&dir).unwrap();
    assert_eq!(joined.len(), 44 + 64_000 * 2);
    assert!(meeting_wav(&dir.join("nothing")).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tracks_need_an_id() {
    assert!(track_from(&json!({"title": "x"})).is_none());
    let t = track_from(&json!({"id": "abc", "title": "T", "duration_s": 12.5})).unwrap();
    assert_eq!((t.id.as_str(), t.duration_s), ("abc", 12.5));
}
