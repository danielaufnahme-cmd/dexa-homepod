//! Tests of `tts` (night voice tests).

use super::request::night_settings;
use super::*;

#[test]
fn the_soft_voice_follows_the_night_hours_and_the_dark() {
    let cfg = NightVoiceConfig::default(); // 22 to 7, gain 0.7, speed 0.9
    assert_eq!(select_profile(&cfg, 14, false), VoiceProfile::NORMAL);
    assert_eq!(select_profile(&cfg, 21, false), VoiceProfile::NORMAL);
    for h in [22, 23, 0, 3, 6] {
        assert_eq!(
            select_profile(&cfg, h, false),
            VoiceProfile {
                gain: 0.7,
                speed: 0.9
            },
            "{h}"
        );
    }
    assert_eq!(select_profile(&cfg, 7, false), VoiceProfile::NORMAL);
    // a dark room at noon is soft too, unless that is switched off
    assert_ne!(select_profile(&cfg, 12, true), VoiceProfile::NORMAL);
    assert_eq!(
        select_profile(
            &NightVoiceConfig {
                when_dark: false,
                ..cfg.clone()
            },
            12,
            true
        ),
        VoiceProfile::NORMAL
    );
    assert_eq!(
        select_profile(
            &NightVoiceConfig {
                enabled: false,
                ..cfg.clone()
            },
            23,
            true
        ),
        VoiceProfile::NORMAL
    );
    // same start and end = never by the clock; daytime window works without wrapping
    assert_eq!(
        select_profile(
            &NightVoiceConfig {
                start_hour: 5,
                end_hour: 5,
                ..cfg.clone()
            },
            5,
            false
        ),
        VoiceProfile::NORMAL
    );
    assert_ne!(
        select_profile(
            &NightVoiceConfig {
                start_hour: 13,
                end_hour: 15,
                ..cfg.clone()
            },
            14,
            false
        ),
        VoiceProfile::NORMAL
    );
    // nonsense settings are clamped: never silent, never louder than normal
    let wild = NightVoiceConfig {
        gain: 0.0,
        speed: 5.0,
        ..cfg.clone()
    };
    assert_eq!(
        select_profile(&wild, 23, false),
        VoiceProfile {
            gain: 0.3,
            speed: 1.0
        }
    );
    let loud = NightVoiceConfig { gain: 9.0, ..cfg };
    assert!(select_profile(&loud, 23, false).gain <= 1.0);
}

#[test]
fn the_profile_sets_gain_and_speech_speed_only() {
    set_voice_profile(VoiceProfile {
        gain: 0.7,
        speed: 0.9,
    });
    assert_eq!(
        current_voice_profile(),
        VoiceProfile {
            gain: 0.7,
            speed: 0.9
        }
    );
    let s = night_settings(current_voice_profile()).unwrap();
    assert!((s.speed - 0.9).abs() < 1e-6);
    set_voice_profile(VoiceProfile::NORMAL);
    assert!(night_settings(current_voice_profile()).is_none()); // daytime requests are unchanged
    assert_eq!(current_voice_profile(), VoiceProfile::NORMAL);
}
