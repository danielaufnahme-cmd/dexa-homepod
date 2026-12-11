//! Tests of `travel`.

use super::*;
use chrono::TimeZone;

use super::leave_by::traffic_factor;

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(y, m, d, h, min, 0)
        .earliest()
        .unwrap()
}

#[test]
fn flight_and_train_codes_are_found() {
    assert_eq!(
        parse_flight_code("Flight FR1234 to Madrid").as_deref(),
        Some("FR1234")
    );
    assert_eq!(
        parse_flight_code("IB 3456 MAD-PRG").as_deref(),
        Some("IB3456")
    );
    assert_eq!(parse_flight_code("LH1120").as_deref(), Some("LH1120"));
    assert_eq!(parse_flight_code("Meet at 1500 to plan 2026"), None);
    assert_eq!(parse_flight_code("Dinner with fr1234 fans"), None);
    assert_eq!(parse_flight_code("Room XX123"), None);

    assert_eq!(
        parse_train_code("ICE 592 nach Berlin").as_deref(),
        Some("ICE 592")
    );
    assert_eq!(
        parse_train_code("RJ71 Praha - Wien").as_deref(),
        Some("RJ 71")
    );
    assert_eq!(
        parse_train_code("tren ave 3142").as_deref(),
        Some("AVE 3142")
    );
    assert_eq!(
        parse_train_code("Ex 142 Ostravan").as_deref(),
        Some("Ex 142")
    );
    assert_eq!(parse_train_code("R 2 D2"), None);
    assert_eq!(parse_train_code("Team sync"), None);
}

#[test]
fn calendar_events_become_trips() {
    let t = parse_trip("Flight FR1234 Prague → Madrid", "Terminal 2, Gate B14").unwrap();
    assert_eq!((t.kind.as_str(), t.code.as_str()), ("flight", "FR1234"));
    assert_eq!(
        (t.origin.as_str(), t.destination.as_str()),
        ("Prague", "Madrid")
    );
    assert_eq!((t.terminal.as_str(), t.gate.as_str()), ("2", "B14"));

    let t = parse_trip("IB3456 MAD-PRG", "").unwrap();
    assert_eq!((t.origin.as_str(), t.destination.as_str()), ("MAD", "PRG"));

    let t = parse_trip("Zug nach Wien", "ICE 592, Gleis 7").unwrap();
    assert_eq!(
        (t.kind.as_str(), t.code.as_str(), t.platform.as_str()),
        ("train", "ICE 592", "7")
    );
    assert_eq!(t.destination, "Wien");

    let t = parse_trip("Train from Prague to Brno", "").unwrap();
    assert_eq!(
        (t.origin.as_str(), t.destination.as_str()),
        ("Prague", "Brno")
    );

    assert_eq!(parse_trip("Trip to Lisbon", "").unwrap().kind, "trip");
    assert!(parse_trip("Dentist", "Gate code 4812").is_none());
    // Words in the description alone never make a trip.
    assert!(parse_trip("Lunch", "Talk about the flight FR1234").is_none());
}

#[test]
fn leave_by_counts_buffer_way_there_delay_and_rush_hour() {
    let s = TravelSettings::default(); // flight 120, train 15, way 30, rush +35 %
                                       // Saturday 2026-12-12 14:00 flight: 14:00 - 2 h - 30 min = 11:30.
    let dep = at(2026, 12, 12, 14, 0);
    assert_eq!(leave_by(dep, 0, "flight", 30, &s), at(2026, 12, 12, 11, 30));
    // A 25 minute delay moves it to 11:55; a negative delay is ignored.
    assert_eq!(
        leave_by(dep, 25, "flight", 30, &s),
        at(2026, 12, 12, 11, 55)
    );
    assert_eq!(
        leave_by(dep, -10, "flight", 30, &s),
        at(2026, 12, 12, 11, 30)
    );
    // Train on the same day: 14:00 - 15 min - 30 min = 13:15.
    assert_eq!(leave_by(dep, 0, "train", 30, &s), at(2026, 12, 12, 13, 15));

    // Tuesday 2026-12-08 10:00 train: on the road at 09:15 → no rush hour.
    assert_eq!(
        leave_by(at(2026, 12, 8, 10, 0), 0, "train", 30, &s),
        at(2026, 12, 8, 9, 15)
    );
    // Tuesday 09:00 train: on the road at 08:15 → rush hour, 30 min becomes 41 (40.5 rounded).
    assert_eq!(
        leave_by(at(2026, 12, 8, 9, 0), 0, "train", 30, &s),
        at(2026, 12, 8, 8, 4)
    );
    assert_eq!(traffic_factor(at(2026, 12, 8, 17, 30), 35), 1.35);
    assert_eq!(traffic_factor(at(2026, 12, 12, 17, 30), 35), 1.0);

    let now = at(2026, 12, 12, 10, 5);
    assert_eq!(
        countdown_text(at(2026, 12, 12, 11, 30), now),
        "Leave in 1 h 25 min"
    );
    assert_eq!(
        countdown_text(at(2026, 12, 12, 10, 17), now),
        "Leave in 12 min"
    );
    assert_eq!(countdown_text(at(2026, 12, 12, 10, 5), now), "Leave now");
    assert_eq!(
        countdown_text(at(2026, 12, 12, 9, 57), now),
        "Should have left 8 min ago"
    );
}

#[test]
fn alerts_fire_once_for_heads_up_leave_and_delay() {
    let dir = std::env::temp_dir().join(format!("homepod-travel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut commands = bus.subscribe_commands();
    let svc = TravelService::new_in(bus.clone(), &dir);
    let spoken = |rx: &mut tokio::sync::broadcast::Receiver<Command>| {
        let mut out = Vec::new();
        while let Ok(c) = rx.try_recv() {
            if let Command::Speak(s) = c {
                out.push(s);
            }
        }
        out
    };

    let dep = at(2030, 6, 15, 14, 0); // a Saturday: leave by 11:30
    let patch = TripPatch {
        kind: Some("flight".into()),
        code: Some("fr1234".into()),
        destination: Some("Madrid".into()),
        depart: Some(dep),
        ..Default::default()
    };
    let trip = svc.add(&patch, "manual", "").unwrap();
    assert_eq!(trip.code, "FR1234");
    assert_eq!(trip.title, "FR1234 to Madrid");
    assert_eq!(trip.leave_by, at(2030, 6, 15, 11, 30));
    assert!(
        svc.add(&TripPatch::default(), "manual", "").is_err(),
        "no departure time, no trip"
    );

    svc.tick_at(at(2030, 6, 15, 9, 0));
    assert!(spoken(&mut commands).is_empty());
    svc.tick_at(at(2030, 6, 15, 11, 18));
    svc.tick_at(at(2030, 6, 15, 11, 19));
    assert_eq!(
        spoken(&mut commands),
        vec!["Leave in 12 minutes for FR1234 to Madrid.".to_owned()]
    );

    // A delay is announced and moves the leave-by time.
    let delayed = svc
        .edit(
            trip.id,
            &TripPatch {
                delay_min: Some(40),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(delayed.status, "Delayed 40 min");
    assert_eq!(delayed.leave_by, at(2030, 6, 15, 12, 10));
    svc.tick_at(at(2030, 6, 15, 11, 20));
    let said = spoken(&mut commands);
    assert_eq!(said.len(), 1);
    assert!(
        said[0].contains("delayed 40 minutes") && said[0].contains("12:10"),
        "{said:?}"
    );

    svc.tick_at(at(2030, 6, 15, 12, 10));
    svc.tick_at(at(2030, 6, 15, 12, 11));
    let said = spoken(&mut commands);
    assert!(
        said.contains(&"Time to leave for FR1234 to Madrid.".to_owned()),
        "{said:?}"
    );
    assert_eq!(
        said.iter()
            .filter(|s| s.starts_with("Time to leave"))
            .count(),
        1
    );

    // Departed, then gone six hours later.
    svc.tick_at(at(2030, 6, 15, 14, 45));
    assert_eq!(svc.list()[0].status, "Departed");
    svc.tick_at(at(2030, 6, 15, 20, 41));
    assert!(svc.list().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn calendar_trips_sync_once_and_stay_removed() {
    let dir = std::env::temp_dir().join(format!("homepod-travel-cal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = TravelService::new_in(Bus::new(), &dir);
    let dep = at(2030, 6, 15, 14, 0);
    assert!(svc
        .sync_calendar_event("uid-1", "Flight LH1120 Prague → Frankfurt", "", dep)
        .unwrap());
    assert!(svc
        .sync_calendar_event(
            "uid-1",
            "Flight LH1120 Prague → Frankfurt",
            "Gate A7",
            dep + chrono::Duration::minutes(30)
        )
        .unwrap());
    assert!(!svc
        .sync_calendar_event("uid-2", "Dentist", "", dep)
        .unwrap());
    let trips = svc.list();
    assert_eq!(trips.len(), 1);
    assert_eq!(
        (trips[0].gate.as_str(), trips[0].source.as_str()),
        ("A7", "calendar")
    );
    assert_eq!(trips[0].depart, dep + chrono::Duration::minutes(30));
    assert_eq!(svc.find(None, "lh 1120").map(|t| t.id), Some(trips[0].id));

    assert!(svc.remove(trips[0].id).unwrap());
    assert!(!svc
        .sync_calendar_event("uid-1", "Flight LH1120 Prague → Frankfurt", "", dep)
        .unwrap());
    assert!(svc.list().is_empty());

    let live: Value = serde_json::from_str(r#"{"data":[{"flight_status":"scheduled","departure":{"delay":25,"terminal":"1","gate":"B14"}}]}"#).unwrap();
    let mut trip = svc
        .add(
            &TripPatch {
                kind: Some("flight".into()),
                code: Some("FR1".into()),
                depart: Some(dep),
                ..Default::default()
            },
            "manual",
            "",
        )
        .unwrap();
    assert!(apply_flight_json(&live, &mut trip));
    assert_eq!(
        (trip.delay_min, trip.gate.as_str(), trip.status.as_str()),
        (25, "B14", "Delayed 25 min")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
