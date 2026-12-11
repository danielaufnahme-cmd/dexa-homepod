use super::gate::CALL_GATE_TEST;
use super::gate::{blocked_playbacks, local_output_allowed, set_call_speaker_mute, LocalSound};
use super::player::play_audio_bytes;
use super::speak::pcm_from_le_bytes;
use super::tones::{play_chime, play_mono_samples};

#[test]
fn a_call_holds_the_local_speaker_silent_but_alarms_still_ring() {
    let _g = CALL_GATE_TEST.lock().unwrap_or_else(|p| p.into_inner());
    set_call_speaker_mute(true, false);
    for k in [LocalSound::Speech, LocalSound::Chime] {
        assert!(!local_output_allowed(k), "{k:?}");
    }
    assert!(
        local_output_allowed(LocalSound::Alarm),
        "alarms ring during a call by default"
    );
    // The real playback functions stop at the gate: no output device is opened (this PC's sound
    // card is never touched while the gate is closed).
    let before = blocked_playbacks();
    play_chime();
    let wav = crate::voice::stt::encode_wav_16k_mono(&[0i16; 1600]);
    play_audio_bytes(wav, "wav").unwrap();
    assert_eq!(blocked_playbacks(), before + 2);
    // `[matrix] call_mute_alarms = true` silences alarms too.
    set_call_speaker_mute(true, true);
    assert!(!local_output_allowed(LocalSound::Alarm));
    play_mono_samples(22_050, &[0.0; 64], LocalSound::Alarm);
    assert_eq!(blocked_playbacks(), before + 3);
    set_call_speaker_mute(false, false);
    for k in [LocalSound::Speech, LocalSound::Chime, LocalSound::Alarm] {
        assert!(local_output_allowed(k), "{k:?} after the call");
    }
}

#[test]
fn pcm_bytes_are_little_endian() {
    assert_eq!(
        pcm_from_le_bytes(&[0x01, 0x00, 0xff, 0xff, 0x7f]),
        vec![1, -1]
    );
}
