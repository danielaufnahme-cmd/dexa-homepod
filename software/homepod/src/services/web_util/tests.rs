//! Tests of `web_util`.

use super::*;
use chrono::{Duration, Timelike};

#[test]
fn departure_accepts_panel_and_rfc3339_text() {
    let d = parse_depart("2026-03-01T14:30").unwrap();
    assert_eq!((d.hour(), d.minute()), (14, 30));
    let r = parse_depart("2026-03-01T14:30:00+00:00").unwrap();
    assert_eq!(r.timestamp(), 1772375400);
    assert!(parse_depart("tomorrow").is_none());
    assert!(parse_depart("").is_none());
}

#[test]
fn trip_patch_only_sets_present_keys() {
    let p = trip_patch(&json!({"gate": "B7", "delay_min": "25", "depart": ""})).unwrap();
    assert_eq!(p.gate.as_deref(), Some("B7"));
    assert_eq!(p.delay_min, Some(25));
    assert!(p.depart.is_none() && p.code.is_none() && p.cancelled.is_none());
    assert!(trip_patch(&json!({"depart": "soon"})).is_err());
    assert_eq!(
        trip_patch(&json!({"delay_min": 99999})).unwrap().delay_min,
        Some(1440)
    );
}

#[test]
fn deck_list_counts_due_cards() {
    let now = Local::now();
    let card = |id, due: Option<DateTime<Local>>| study::Card {
        id,
        question: "q".into(),
        answer: "a".into(),
        correct_count: 0,
        miss_count: 0,
        ease: 2.5,
        interval_days: 0.0,
        next_due: due,
    };
    let deck = study::Deck {
        slug: "x".into(),
        title: "X".into(),
        language: "English".into(),
        created: String::new(),
        cards: vec![
            card(1, None),
            card(2, Some(now - Duration::days(1))),
            card(3, Some(now + Duration::days(2))),
        ],
    };
    let v = decks_json(&[deck], now);
    assert_eq!(v["decks"][0]["cards"], 3);
    assert_eq!(v["decks"][0]["due"], 2);
}

#[test]
fn parcel_json_adds_text_and_link() {
    let p = PackageItem {
        id: 1,
        carrier: "DHL".into(),
        tracking: "123".into(),
        label: "Pi".into(),
        status: crate::bus::PackageStatus::InTransit,
        source: "manual".into(),
        updated: Local::now(),
        note: String::new(),
    };
    let v = package_json(&p);
    assert_eq!(v["status_text"], "In Transit");
    assert!(v["track_url"].is_string());
    assert_eq!(v["tracking"], "123");
}
