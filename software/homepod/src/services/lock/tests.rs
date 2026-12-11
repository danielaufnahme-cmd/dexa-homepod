//! Tests of `lock`.

use super::*;
use crate::bus::Bus;
use serde_json::Value;

fn svc(tag: &str) -> LockService {
    let dir = std::env::temp_dir().join(format!("homepod-lock-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    LockService::new_in(Bus::new(), &dir, &LockConfig::default())
}

#[test]
fn lockout_doubles_up_to_fifteen_minutes() {
    let v: Vec<u64> = (1..=7).map(lockout_secs).collect();
    assert_eq!(v, [60, 120, 240, 480, 900, 900, 900]);
    assert_eq!(lockout_secs(0), 0);
    assert_eq!(lockout_secs(500), 900);
}

#[test]
fn pin_format_and_hash() {
    assert!(valid_pin("0042"));
    for bad in ["", "123", "12345", "12a4", "١٢٣٤", " 123"] {
        assert!(!valid_pin(bad), "{bad:?}");
    }
    let rec = hash_pin("1234").unwrap();
    assert!(pin_matches(&rec, "1234"));
    assert!(!pin_matches(&rec, "1235"));
    let again = hash_pin("1234").unwrap();
    assert_ne!(rec.salt, again.salt, "random salt");
    assert!(!rec.hash.contains("1234"));
    assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"abc", b"ab"));
}

#[test]
fn five_wrong_tries_lock_the_pad_and_a_good_pin_resets() {
    let s = svc("tries");
    s.set_pin(None, "4321", 0).unwrap();
    s.lock_now(0).unwrap();
    for i in 1..=4 {
        assert_eq!(
            s.unlock_pin("0000", 1000),
            PinResult::Wrong { tries_left: 5 - i }
        );
    }
    assert_eq!(
        s.unlock_pin("0000", 1000),
        PinResult::LockedOut { secs: 60 }
    );
    // Even the right PIN is refused during the lockout.
    assert_eq!(
        s.unlock_pin("4321", 2000),
        PinResult::LockedOut { secs: 59 }
    );
    assert!(s.is_locked());
    // After it: the right PIN works and clears the strikes.
    assert_eq!(s.unlock_pin("4321", 61_001), PinResult::Ok);
    assert!(!s.is_locked());
    s.lock_now(70_000).unwrap();
    for _ in 0..5 {
        s.unlock_pin("1111", 70_000);
    }
    assert_eq!(
        s.info().lockout_until,
        70_000 + 60_000,
        "strikes were reset, so 60 s again"
    );
    // A second block doubles.
    for _ in 0..5 {
        s.unlock_pin("1111", 131_000);
    }
    assert_eq!(s.info().lockout_until, 131_000 + 120_000);
}

#[test]
fn allowed_follows_pin_lock_and_areas() {
    let s = svc("allowed");
    assert!(s.allowed(Area::Meetings), "no PIN: open");
    assert!(s.lock_now(0).is_err());
    s.set_pin(None, "1111", 0).unwrap();
    s.set_options(
        Some(vec![Area::Meetings, Area::Terminal]),
        None,
        None,
        None,
        None,
    );
    assert!(s.allowed(Area::Meetings));
    s.lock_now(0).unwrap();
    assert!(!s.allowed(Area::Meetings));
    assert!(!s.allowed(Area::Terminal));
    assert!(s.allowed(Area::Receipts), "not a protected area");
    assert_eq!(s.unlock_pin("1111", 1), PinResult::Ok);
    assert!(s.allowed(Area::Meetings));
}

#[test]
fn changing_the_pin_needs_old_pin_or_unlocked_session() {
    let s = svc("change");
    s.set_pin(None, "1111", 0).unwrap();
    // Unlocked: allowed without the old PIN.
    s.set_pin(None, "2222", 0).unwrap();
    s.lock_now(0).unwrap();
    assert!(s.set_pin(None, "3333", 1).is_err());
    assert!(s.set_pin(Some("9999"), "3333", 1).is_err());
    s.set_pin(Some("2222"), "3333", 1).unwrap();
    assert_eq!(s.unlock_pin("3333", 2), PinResult::Ok);
    assert!(s.set_pin(None, "12", 3).is_err(), "must be 4 digits");
    s.set_pin(None, "", 3).unwrap();
    assert!(!s.has_pin() && s.allowed(Area::Meetings));
}

#[test]
fn faces_unlock_and_unknown_faces_lock() {
    let s = svc("faces");
    s.set_pin(None, "1111", 0).unwrap();
    s.set_options(None, None, None, None, Some(vec!["Dad".into()]));
    s.lock_now(0).unwrap();
    s.on_face("Stranger", true, 10);
    assert!(s.is_locked(), "known but not on the list");
    s.on_face("dad", true, 20);
    assert!(!s.is_locked());
    // Unknown face while the owner is around: stays open.
    s.on_face("", false, 25_000);
    assert!(!s.is_locked());
    // Unknown face, owner gone for more than 30 s: locks.
    s.on_face("", false, 60_000);
    assert!(s.is_locked());
    // Guest mode blocks face unlock until the PIN.
    s.set_guest(true, 70_000);
    s.on_face("Dad", true, 71_000);
    assert!(s.is_locked());
    assert_eq!(s.unlock_pin("1111", 72_000), PinResult::Ok);
    assert!(!s.info().guest);
}

#[test]
fn idle_auto_lock() {
    let s = svc("idle");
    s.set_pin(None, "1111", 0).unwrap();
    s.set_options(None, Some(2), None, None, None);
    s.touch(1_000);
    s.tick(100_000);
    assert!(!s.is_locked());
    s.touch(100_000);
    s.tick(100_000 + 119_000);
    assert!(!s.is_locked());
    s.tick(100_000 + 120_000);
    assert!(s.is_locked());
    // 0 = never.
    s.unlock_pin("1111", 300_000);
    s.set_options(None, Some(0), None, None, None);
    s.tick(300_000 + 99_999_999);
    assert!(!s.is_locked());
}

#[test]
fn state_survives_a_restart_and_never_stores_the_pin() {
    let dir = std::env::temp_dir().join(format!("homepod-lock-persist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let a = LockService::new_in(Bus::new(), &dir, &LockConfig::default());
    a.set_pin(None, "7391", 0).unwrap();
    a.lock_now(0).unwrap();
    let raw = std::fs::read_to_string(dir.join("state/lock.json")).unwrap();
    assert!(!raw.contains("7391"));
    let b = LockService::new_in(Bus::new(), &dir, &LockConfig::default());
    assert!(b.is_locked());
    assert_eq!(b.unlock_pin("7391", 5), PinResult::Ok);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn event_never_carries_the_pin() {
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let dir = std::env::temp_dir().join(format!("homepod-lock-ev-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = LockService::new_in(bus, &dir, &LockConfig::default());
    s.set_pin(None, "5555", 0).unwrap();
    s.lock_now(0).unwrap();
    while let Ok(e) = rx.try_recv() {
        assert!(!format!("{e:?}").contains("5555"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tables_map_paths_and_tools() {
    assert_eq!(path_area("/api/meetings/detail"), Some(Area::Meetings));
    assert_eq!(path_area("/api/receipts"), Some(Area::Receipts));
    assert_eq!(path_area("/api/lock/unlock"), None);
    assert_eq!(path_area("/api/music/library"), None);
    assert_eq!(path_area("/api/pcscreen/ask"), Some(Area::PcScreenshots));
    assert_eq!(
        tool_area("meetings_latest", &Value::Null),
        Some(Area::Meetings)
    );
    assert_eq!(
        tool_area("dexa_pc_link", &serde_json::json!({"action": "play_on_pc"})),
        None
    );
    assert_eq!(
        tool_area("dexa_pc_link", &serde_json::json!({"action": "run_macro"})),
        Some(Area::Macros)
    );
    assert_eq!(
        tool_area("dexa_pc_link", &serde_json::json!({"action": "open_email"})),
        Some(Area::Emails)
    );
    assert_eq!(tool_area("receipts", &Value::Null), Some(Area::Receipts));
    assert_eq!(
        tool_area("terminal", &Value::Null),
        None,
        "there is no such tool; the terminal is on-device only"
    );
    assert_eq!(Area::parse("pc_screenshots"), Some(Area::PcScreenshots));
    for a in Area::ALL {
        assert_eq!(Area::parse(a.name()), Some(a));
    }
}

#[test]
fn first_pin_only_from_the_device_and_changes_need_the_old_pin_from_the_network() {
    use PinChangeGate::*;
    assert_eq!(pin_change_gate(false, false, false, false), NeedLoopback);
    assert_eq!(pin_change_gate(false, false, false, true), NeedLoopback);
    assert_eq!(pin_change_gate(false, false, true, false), Allowed);
    assert_eq!(pin_change_gate(true, false, false, false), NeedOldPin);
    assert_eq!(pin_change_gate(true, false, false, true), Allowed);
    assert_eq!(pin_change_gate(true, false, true, false), Allowed);
    assert_eq!(
        pin_change_gate(true, true, false, false),
        Allowed,
        "set_pin itself demands the old PIN while locked"
    );
}

#[test]
fn tool_table_names_are_registered_tools() {
    let names: Vec<String> = crate::tools::all()
        .iter()
        .map(|t| t.spec()["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(names.len() > 40, "registry looks empty: {names:?}");
    for (name, _) in TOOL_AREAS {
        assert!(
            names.iter().any(|n| n == name),
            "lock table names '{name}', which is not a registered tool: {names:?}"
        );
    }
    assert!(names.iter().any(|n| n == "dexa_pc_link"));
    // No duplicates in the table.
    for (i, (a, _)) in TOOL_AREAS.iter().enumerate() {
        assert!(TOOL_AREAS[i + 1..].iter().all(|(b, _)| a != b), "{a} twice");
    }
}

/// Mixer, hotspot, USB, parcels: every web path and voice tool is mapped, and the area follows the lock.
#[test]
fn mixer_hotspot_usb_and_parcels_are_behind_the_lock() {
    let none = Value::Null;
    let paths = [
        ("/api/mixer", Area::Mixer),
        ("/api/mixer/pc/brightness", Area::Mixer),
        ("/api/pc/brightness", Area::Mixer),
        ("/api/pc/nightlight", Area::Mixer),
        ("/api/hotspot/off", Area::Hotspot),
        ("/api/net", Area::Hotspot),
        ("/api/net/hotspot", Area::Hotspot),
        ("/api/net/wifi-qr.png", Area::Hotspot),
        ("/api/usb/eject", Area::Usb),
        ("/api/packages", Area::Packages),
        ("/api/notifications", Area::Packages),
    ];
    for (p, a) in paths {
        assert_eq!(path_area(p), Some(a), "{p}");
    }
    assert_eq!(path_area("/api/pc/chat"), None);
    let tools = [
        ("mixer", Area::Mixer),
        ("hotspot", Area::Hotspot),
        ("usb_drives", Area::Usb),
        ("package_track", Area::Packages),
        ("package_list", Area::Packages),
    ];
    for (t, a) in tools {
        assert_eq!(tool_area(t, &none), Some(a), "{t}");
    }
    // Locked: refused. Unlocked, or no PIN at all: allowed.
    let s = svc("new_areas");
    let new = [Area::Mixer, Area::Hotspot, Area::Usb, Area::Packages];
    assert!(new.iter().all(|a| s.allowed(*a)), "no PIN: open");
    s.set_pin(None, "1111", 0).unwrap();
    assert!(new.iter().all(|a| s.allowed(*a)), "unlocked");
    s.lock_now(0).unwrap();
    assert!(new.iter().all(|a| !s.allowed(*a)), "locked");
    assert_eq!(s.unlock_pin("1111", 10), PinResult::Ok);
    assert!(new.iter().all(|a| s.allowed(*a)));
    // An area the owner switched off stays open while locked.
    s.set_options(Some(vec![Area::Mixer]), None, None, None, None);
    s.lock_now(20).unwrap();
    assert!(!s.allowed(Area::Mixer) && s.allowed(Area::Usb));
}

/// A lock.json written before a feature was removed still names its area (`qr_scan`): it loads with the PIN kept.
#[test]
fn old_lock_file_with_a_removed_area_keeps_its_pin() {
    let dir = std::env::temp_dir().join(format!("homepod-lock-oldarea-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = LockService::new_in(Bus::new(), &dir, &LockConfig::default());
    s.set_pin(None, "2468", 0).unwrap();
    let path = dir.join("state/lock.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["areas"] = serde_json::json!(["meetings", "qr_scan", "mixer"]);
    std::fs::write(&path, v.to_string()).unwrap();
    let again = LockService::new_in(Bus::new(), &dir, &LockConfig::default());
    again.lock_now(0).unwrap();
    assert!(
        !again.allowed(Area::Meetings) && !again.allowed(Area::Mixer),
        "PIN and areas kept"
    );
    assert!(again.allowed(Area::Hotspot), "only the listed areas");
    assert_eq!(again.unlock_pin("2468", 10), PinResult::Ok);
}
