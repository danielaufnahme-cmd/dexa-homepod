//! Tests of mode switching, the trip card, captive portals and persistence.

use super::support::{battery, svc, temp};

use super::*;

#[test]
fn welcome_home_needs_a_trip_first() {
    let mut t = AwayTracker::default();
    let at_desk = HomeSignals {
        wall_power: true,
        home_wifi: true,
        home_ethernet: false,
    };
    // Switched on at the desk, still plugged in: stays on.
    assert!(!t.update(CarryKind::General, at_desk, true));
    assert!(!t.update(CarryKind::General, at_desk, true));
    // On the road.
    assert!(!t.update(CarryKind::General, HomeSignals::default(), true));
    // Each home signal alone ends it.
    for home in [
        HomeSignals {
            wall_power: true,
            ..Default::default()
        },
        HomeSignals {
            home_wifi: true,
            ..Default::default()
        },
        HomeSignals {
            home_ethernet: true,
            ..Default::default()
        },
    ] {
        let mut t2 = t;
        assert!(t2.update(CarryKind::General, home, true), "{home:?}");
    }
    // The school bag: only wall power, and only when the option is on.
    let mut s = AwayTracker { been_away: true };
    assert!(!s.update(
        CarryKind::School,
        HomeSignals {
            home_wifi: true,
            ..Default::default()
        },
        true
    ));
    assert!(s.update(
        CarryKind::School,
        HomeSignals {
            wall_power: true,
            ..Default::default()
        },
        true
    ));
    assert!(!s.update(
        CarryKind::School,
        HomeSignals {
            wall_power: true,
            ..Default::default()
        },
        false
    ));
    assert!(!s.update(CarryKind::Off, at_desk, true));
}

#[test]
fn carry_mode_auto_exits_at_home_and_restores_the_80_percent_limit() {
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (s, _bus) = svc("home");
    // At the desk before the trip: 100 % charge armed, then the mode.
    assert!(s
        .action("pretrip", "on")
        .contains(&Effect::ChargeLimit(100)));
    assert_eq!(s.view().charge_limit_pct, 100);
    s.set_mode(CarryKind::General, 1000);
    let desk = HomeSignals {
        wall_power: true,
        ..Default::default()
    };
    assert!(
        s.tick(1005, Some(40.0), desk, false, false).is_empty(),
        "still at the desk: the mode stays"
    );
    assert_eq!(s.mode(), CarryKind::General);
    assert_eq!(school::carry_kind(), CarryKind::General);
    s.action("sun_boost", "on");
    s.action("offline_first", "on");
    assert!(offline_first());
    // Away, then home Wi-Fi.
    assert!(s
        .tick(2000, Some(40.0), HomeSignals::default(), false, false)
        .is_empty());
    let back = s.tick(
        3000,
        Some(40.0),
        HomeSignals {
            home_wifi: true,
            ..Default::default()
        },
        false,
        false,
    );
    assert_eq!(s.mode(), CarryKind::Off);
    assert!(
        back.contains(&Effect::ChargeLimit(80)),
        "80 % battery health limit is back"
    );
    assert!(back
        .iter()
        .any(|e| matches!(e, Effect::Emit(Event::Toast(t)) if t.contains("Welcome home"))));
    assert!(back.iter().any(|e| matches!(e, Effect::Emit(Event::Carry(v)) if v.mode == "off" && !v.pretrip_charge && v.charge_limit_pct == 80)));
    // Everything is handed back: no carry lock, no guard, cloud allowed again.
    assert_eq!(school::carry_kind(), CarryKind::Off);
    assert!(school::current_guard().is_none());
    assert!(!offline_first());
    let v = s.view();
    assert!(!v.sun_boost && !v.offline_first && !v.screen_off_audio);
}

#[test]
fn carry_mode_switches() {
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (s, _bus) = svc("switches");
    // Outside Carry Mode the travel switches say so.
    assert!(s
        .action("sun_boost", "on")
        .iter()
        .any(|e| matches!(e, Effect::Emit(Event::Toast(_)))));
    assert!(!s.view().sun_boost);
    s.set_mode(CarryKind::General, 1000);
    s.action("sun_boost", "on");
    assert_eq!(
        school::current_guard().unwrap().brightness,
        Some(0.95),
        "90–100 % in the sun"
    );
    s.action("sun_boost", "off");
    assert_eq!(
        school::current_guard().unwrap().brightness,
        Some(0.30),
        "back to 30 % indoors"
    );
    // Screen-off audio: screen off now, the knob keeps its music job.
    let _ = school::take_sleep_request();
    s.action("screen_off_audio", "on");
    assert!(school::take_sleep_request());
    assert!(school::inputs().screen_off_audio);
    // Offline first follows the connection by itself, and a hand switch is not undone by it.
    assert!(s.on_offline(true) && offline_first());
    assert!(s.on_offline(false) && !offline_first());
    s.action("offline_first", "on");
    assert!(!s.on_offline(false) && offline_first());
    // External screen: asked once per plug-in; the choice starts the right thing.
    assert!(s
        .tick(1010, Some(40.0), HomeSignals::default(), false, true)
        .contains(&Effect::Emit(Event::MonitorPicker(true))));
    assert!(s
        .tick(1015, Some(40.0), HomeSignals::default(), false, true)
        .is_empty());
    assert!(s
        .action("monitor", "desktop")
        .contains(&Effect::Send(Command::EnterDesktopMode)));
    assert!(s
        .action("monitor", "cinema")
        .contains(&Effect::Send(Command::CinemaScan)));
    // iPhone tethering is noticed.
    assert!(s
        .tick(1020, Some(40.0), HomeSignals::default(), true, true)
        .iter()
        .any(|e| matches!(e, Effect::Emit(Event::Toast(t)) if t.contains("iPhone"))));
    assert!(s.view().tethered);
    assert!(s
        .action("deep_off", "")
        .contains(&Effect::Shutdown("Deep Off")));
    assert!(s
        .action("privacy_lock", "on")
        .contains(&Effect::PrivacyLock));
    assert!(s
        .action("hotel_router", "on")
        .contains(&Effect::HotelRouter(true)));
    assert!(s.action("captive", "").contains(&Effect::ProbeCaptive));
    // Leaving switches the hotel router off again.
    assert!(s
        .set_mode(CarryKind::Off, 1100)
        .contains(&Effect::HotelRouter(false)));
}

#[test]
fn battery_countdown_at_the_present_draw() {
    // 3S 3500 mAh = 37.8 Wh. Half full at 9 W (movie) is 2 h 06; at 3.5 W (screen-off audio) 5 h 24.
    let wh = 3.5 * 3.0 * 3.6;
    assert_eq!(runtime_minutes(50.0, wh, 9.0), 126);
    assert_eq!(runtime_minutes(50.0, wh, 3.5), 324);
    assert_eq!(runtime_minutes(50.0, wh, 0.0), 0);
    assert_eq!(runtime_label(126, Activity::Movie), "2 h 06 min (movie)");
    assert_eq!(
        runtime_label(324, Activity::ScreenOffAudio),
        "5 h 24 min (screen-off audio)"
    );
    assert_eq!(runtime_label(45, Activity::Idle), "45 min (idle)");
    assert_eq!(runtime_label(0, Activity::Idle), "");
    assert_eq!(activity(true, true, false), Activity::Movie);
    assert_eq!(activity(false, true, true), Activity::ScreenOffAudio);
    assert_eq!(activity(false, true, false), Activity::Music);
    assert_eq!(activity(false, false, true), Activity::Idle);
    // A 5000 mAh pack (3× 21700) lasts longer at the same draw.
    assert!(runtime_minutes(50.0, 5.0 * 3.0 * 3.6, 9.0) > 126);
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (s, _bus) = svc("countdown");
    s.set_mode(CarryKind::General, 1000);
    s.on_power(&battery(50.0, 9.0));
    let v = s.view();
    assert!(v.on_battery && v.runtime_min == 126 && v.runtime_label.starts_with("2 h 06 min"));
    s.set_mode(CarryKind::Off, 1100);
}

#[test]
fn captive_portal_probe() {
    let probe = "http://connectivitycheck.gstatic.com/generate_204";
    assert_eq!(captive_from_response(204, None, probe), None);
    assert_eq!(
        captive_from_response(302, Some("https://hotel.example/login?x=1"), probe).as_deref(),
        Some("https://hotel.example/login?x=1")
    );
    assert_eq!(
        captive_from_response(302, Some("/relative"), probe).as_deref(),
        Some(probe)
    );
    assert_eq!(
        captive_from_response(200, None, probe).as_deref(),
        Some(probe)
    );
    assert_eq!(captive_from_response(503, None, probe), None);
}

#[test]
fn iphone_tethering_and_the_external_screen_are_found_in_sysfs() {
    assert!(is_iphone_tether("ipheth\n") && !is_iphone_tether("r8152"));
    let root = temp("sysfs");
    std::fs::create_dir_all(root.join("drm/card1-HDMI-A-1")).unwrap();
    std::fs::create_dir_all(root.join("drm/card1-DSI-1")).unwrap();
    std::fs::write(root.join("drm/card1-DSI-1/status"), "connected\n").unwrap();
    std::fs::write(root.join("drm/card1-HDMI-A-1/status"), "disconnected\n").unwrap();
    assert!(
        !hdmi_connected_in(&root.join("drm")),
        "the built-in DSI panel is not an external screen"
    );
    std::fs::write(root.join("drm/card1-HDMI-A-1/status"), "connected\n").unwrap();
    assert!(hdmi_connected_in(&root.join("drm")));
    assert!(net_drivers(&root.join("missing")).is_empty());
}

#[test]
fn the_trip_card_works_offline() {
    let cfg = TripConfig {
        hotel_name: "Hotel Sol".into(),
        hotel_address: "Calle Mayor 1, Málaga".into(),
        bookings: vec!["FR1234 PRG → AGP".into()],
        emergency: vec!["Mum: +420 600 000 000".into(), "bad line".into()],
    };
    let card = trip_card(&cfg);
    assert_eq!(card.hotel_address, "Calle Mayor 1, Málaga");
    assert_eq!(card.bookings.len(), 1);
    assert!(card.emergency.iter().any(|(_, n)| n == "112"));
    assert!(card
        .emergency
        .iter()
        .any(|(l, n)| l == "Mum" && n == "+420 600 000 000"));
    assert!(card.phrases.len() >= 20);
    assert!(card
        .phrases
        .iter()
        .all(|p| !p.en.is_empty() && !p.es.is_empty() && !p.de.is_empty() && !p.cs.is_empty()));
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (s, _bus) = svc("trip");
    assert!(s
        .action("trip_card", "")
        .iter()
        .any(|e| matches!(e, Effect::Emit(Event::TripCard(_)))));
}

#[test]
fn the_mode_survives_a_restart_and_an_old_dashboard_flag_is_ignored() {
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = temp("restart");
    let bus = Bus::new();
    let s = CarryService::new_in(bus.clone(), &Config::default(), &dir);
    s.set_mode(CarryKind::General, 1000);
    drop(s);
    // A carry.json from before the Car Dashboard was removed still has its flag: it loads all the same.
    let path = dir.join("state/carry.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["car_dashboard"] = serde_json::Value::Bool(true);
    std::fs::write(&path, v.to_string()).unwrap();
    let s = CarryService::new_in(bus, &Config::default(), &dir);
    assert_eq!(s.mode(), CarryKind::General);
    s.set_mode(CarryKind::Off, 1100);
}
