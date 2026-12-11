//! Tests of `whereis`.

use super::*;
use chrono::TimeZone;

#[test]
fn fuzzy_matching_handles_plurals_typos_and_extra_words() {
    assert_eq!(match_score("where are my keys", "keys"), 1.0);
    assert!(match_score("where are my keys", "key") >= 0.9);
    assert!(match_score("where are my car keys", "keys") >= 0.5);
    assert!(match_score("keys", "car keys") >= 0.9);
    assert!(match_score("pasport", "passport") >= 0.8);
    assert!(match_score("glasses", "reading glasses") >= 0.9);
    assert!(match_score("charger", "phone charger") >= 0.9);
    assert!(match_score("battery", "batteries") >= 0.9);
    assert_eq!(match_score("keys", "wallet"), 0.0);
    assert_eq!(match_score("where is my", "keys"), 0.0); // only stop words
    assert_eq!(match_score("keys", ""), 0.0);
    assert!(match_score("wallet", "walnut") < 0.5);
    // half the words match: half the score
    let s = match_score("blue umbrella", "umbrella");
    assert!((0.45..=0.55).contains(&s), "{s}");
}

#[test]
fn places_are_stored_replaced_found_and_forgotten() {
    let dir = std::env::temp_dir().join(format!("homepod-whereis-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = Places::new_in(&dir);
    let now = chrono::Local
        .with_ymd_and_hms(2026, 12, 9, 18, 30, 0)
        .unwrap();
    let keys = svc
        .remember("keys", "in the blue bowl", Some(&[0xFF, 0xD8]), now)
        .unwrap();
    svc.remember("passport", "top drawer of the desk", None, now)
        .unwrap();
    assert!(svc.photo_path(keys.id).is_some());
    assert_eq!(
        svc.find("where are my keys").unwrap().place,
        "in the blue bowl"
    );
    assert_eq!(svc.find("where is my pasport").unwrap().item, "passport");
    assert!(svc.find("where is the submarine").is_none());
    // same item again replaces the old entry (and parks its picture)
    let k2 = svc
        .remember(
            "Keys",
            "on the hook",
            None,
            now + chrono::Duration::minutes(5),
        )
        .unwrap();
    assert_eq!(svc.list().len(), 2);
    assert_eq!(svc.find("keys").unwrap().id, k2.id);
    assert!(dir.join("whereis/replaced/place-1.jpg").is_file());
    assert!(svc.remember("", "x", None, now).is_err());
    assert!(svc.remember("x", "  ", None, now).is_err());
    assert_eq!(Places::new_in(&dir).list().len(), 2);
    assert!(svc.forget(k2.id).unwrap());
    assert!(!svc.forget(k2.id).unwrap());
    assert!(svc.find("keys").is_none());
}

#[test]
fn the_answer_says_when() {
    let p = Place {
        id: 1,
        item: "keys".into(),
        place: "in the blue bowl".into(),
        time: "2026-12-08 18:30".into(),
        photo: String::new(),
    };
    let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 9)
        .unwrap()
        .and_hms_opt(9, 0, 0)
        .unwrap();
    assert_eq!(
        answer_sentence(&p, now),
        "Your keys: in the blue bowl (you told me yesterday at 18:30)."
    );
}
