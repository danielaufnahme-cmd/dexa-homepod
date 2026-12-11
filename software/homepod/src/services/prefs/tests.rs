//! Tests of `prefs`.

use super::*;

#[test]
fn prefs_are_validated_saved_and_announced() {
    let dir = std::env::temp_dir().join(format!("homepod-prefs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = PrefsService::new_in(bus.clone(), dir.clone());
    assert_eq!(svc.snapshot().clock_face, "modern");

    assert!(svc.set("clock_face", "sundial").is_err());
    assert!(svc.set("nonsense", "1").is_err());
    assert!(svc.set("slideshow", "maybe").is_err());
    assert!(rx.try_recv().is_err(), "a refused change announces nothing");

    assert!(svc.set("clock_face", "neon").is_err(), "removed face");
    svc.set("clock_face", "analog").unwrap();
    svc.set("slideshow", "true").unwrap();
    assert_eq!(
        svc.set("slideshow_interval_s", "1")
            .unwrap()
            .slideshow_interval_s,
        4
    );
    assert!(matches!(rx.try_recv(), Ok(Event::UiPrefs(p)) if p.clock_face == "analog"));

    let again = PrefsService::new_in(bus, dir.clone()).snapshot();
    assert_eq!(again.clock_face, "analog");
    assert!(again.slideshow);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_old_prefs_file_with_removed_keys_and_faces_still_loads() {
    let dir = std::env::temp_dir().join(format!("homepod-prefs-old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    let old = "clock_face = \"neon\"\nvisualizer = \"vu\"\nslideshow = true\nhealth_coach = true\nanti_oversleep = true\ndnd = true\nsleep_minutes = 30\n";
    std::fs::write(dir.join("state").join("prefs.toml"), old).unwrap();
    let bus = Bus::new();
    let svc = PrefsService::new_in(bus.clone(), dir.clone());
    let p = svc.snapshot();
    assert_eq!(
        p.clock_face, "modern",
        "a removed face falls back to Modern"
    );
    assert!(
        p.slideshow && p.dnd && bus.dnd(),
        "the kept settings are read, not reset"
    );
    assert_eq!(p.sleep_minutes, 30);
    assert_eq!(
        std::fs::read_to_string(dir.join("state").join("prefs.toml")).unwrap(),
        old,
        "loading leaves the file alone"
    );
    for face in ["flip", "weather", "neon"] {
        assert!(svc.set("clock_face", face).is_err(), "{face} is gone");
    }
    for key in ["visualizer"] {
        assert!(svc.set(key, "true").is_err(), "{key} is gone");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_default_carry_profile_is_school_validated_and_saved() {
    let dir = std::env::temp_dir().join(format!("homepod-prefs-carry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let svc = PrefsService::new_in(bus.clone(), dir.clone());
    assert_eq!(svc.snapshot().carry_profile, "school");
    assert!(svc.set("carry_profile", "travel").is_err());
    assert!(svc.set("carry_profile", "off").is_err());
    assert_eq!(
        svc.set("carry_profile", "carry").unwrap().carry_profile,
        "carry"
    );
    assert_eq!(
        PrefsService::new_in(bus.clone(), dir.clone())
            .snapshot()
            .carry_profile,
        "carry",
        "kept over a restart"
    );
    svc.set("carry_profile", "school").unwrap();
    // A prefs file from before the setting existed reads as School.
    std::fs::write(
        dir.join("state").join("prefs.toml"),
        "clock_face = \"flip\"\n",
    )
    .unwrap();
    assert_eq!(
        PrefsService::new_in(bus, dir.clone())
            .snapshot()
            .carry_profile,
        "school"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn do_not_disturb_and_the_sleep_timer_are_saved_and_drive_the_bus_gate() {
    let dir = std::env::temp_dir().join(format!("homepod-prefs-dnd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let svc = PrefsService::new_in(bus.clone(), dir.clone());
    assert!(!bus.dnd());
    svc.set("dnd", "on").unwrap();
    assert!(bus.dnd());
    assert!(
        svc.set("sleep_minutes", "20").is_err(),
        "only 15 / 30 / 45 / 60 or 0"
    );
    assert_eq!(svc.set("sleep_minutes", "45").unwrap().sleep_minutes, 45);
    assert!(svc.set("sleep_sound", "jungle").is_err());
    svc.set("sleep_sound", "ocean").unwrap();

    // A restart keeps Do Not Disturb on, and the new bus follows it.
    let bus2 = Bus::new();
    let again = PrefsService::new_in(bus2.clone(), dir.clone()).snapshot();
    assert!(again.dnd && bus2.dnd());
    assert_eq!(
        (again.sleep_minutes, again.sleep_sound.as_str()),
        (45, "ocean")
    );
    svc.set("dnd", "false").unwrap();
    assert!(!bus.dnd());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_action_button_choice_is_validated_saved_and_defaults_to_knob_mode() {
    let dir = std::env::temp_dir().join(format!("homepod-prefs-action-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let svc = PrefsService::new_in(bus.clone(), dir.clone());
    assert_eq!(svc.snapshot().action_button, "knob_mode");
    assert!(svc.set("action_button", "aux").is_err());
    assert_eq!(
        svc.set("action_button", "timer5").unwrap().action_button,
        "timer5"
    );
    assert_eq!(
        PrefsService::new_in(bus.clone(), dir.clone())
            .snapshot()
            .action_button,
        "timer5",
        "kept over a restart"
    );
    // A prefs file from before the setting existed reads as Knob mode.
    std::fs::write(dir.join("state").join("prefs.toml"), "dnd = true\n").unwrap();
    let old = PrefsService::new_in(bus, dir.clone()).snapshot();
    assert!(old.dnd);
    assert_eq!(old.action_button, "knob_mode");
    let _ = std::fs::remove_dir_all(&dir);
}
