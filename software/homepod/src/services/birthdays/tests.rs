//! Tests of `birthdays`.

use super::*;
use chrono::NaiveDate;

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

#[test]
fn milestones_fall_exactly_on_their_days() {
    // birthday 14 March, in 2027
    let cases = [
        (d(2027, 2, 14), Some(Milestone::Month)),
        (d(2027, 2, 28), Some(Milestone::TwoWeeks)),
        (d(2027, 3, 7), Some(Milestone::Week)),
        (d(2027, 3, 11), Some(Milestone::Days3)),
        (d(2027, 3, 12), Some(Milestone::Days2)),
        (d(2027, 3, 13), Some(Milestone::Day1)),
        (d(2027, 3, 14), Some(Milestone::Today)),
        (d(2027, 2, 15), None),
        (d(2027, 3, 10), None),
        (d(2027, 3, 15), None),
        (d(2027, 3, 6), None),
    ];
    for (today, want) in cases {
        assert_eq!(milestone_today(3, 14, today).map(|x| x.0), want, "{today}");
    }
    // across the new year: 2 January, looked at on 2 December and 19 December
    assert_eq!(
        milestone_today(1, 2, d(2026, 12, 2)).map(|x| x.0),
        Some(Milestone::Month)
    );
    assert_eq!(
        milestone_today(1, 2, d(2026, 12, 19)).map(|x| x.0),
        Some(Milestone::TwoWeeks)
    );
    assert_eq!(
        milestone_today(1, 2, d(2026, 12, 19)).unwrap().1,
        d(2027, 1, 2)
    );
}

#[test]
fn a_month_before_handles_short_months() {
    // 31 March: "a month before" is 28 February (or 29), never skipped
    assert_eq!(
        milestone_today(3, 31, d(2027, 2, 28)).map(|x| x.0),
        Some(Milestone::Month)
    );
    assert_eq!(
        milestone_today(3, 31, d(2028, 2, 29)).map(|x| x.0),
        Some(Milestone::Month)
    );
    assert!(milestone_today(3, 31, d(2027, 2, 27)).is_none());
}

#[test]
fn leap_day_birthdays_move_to_28_february_in_other_years() {
    assert_eq!(occurrence(2, 29, 2027), Some(d(2027, 2, 28)));
    assert_eq!(occurrence(2, 29, 2028), Some(d(2028, 2, 29)));
    assert_eq!(
        milestone_today(2, 29, d(2027, 2, 28)).map(|x| x.0),
        Some(Milestone::Today)
    );
    assert_eq!(
        milestone_today(2, 29, d(2027, 2, 21)).map(|x| x.0),
        Some(Milestone::Week)
    );
    assert_eq!(
        milestone_today(2, 29, d(2028, 2, 29)).map(|x| x.0),
        Some(Milestone::Today)
    );
    assert_eq!(
        milestone_today(2, 29, d(2028, 2, 28)).map(|x| x.0),
        Some(Milestone::Day1)
    );
    // the day after a passed birthday counts down to next year's
    assert_eq!(next_occurrence(3, 14, d(2027, 3, 15)), Some(d(2028, 3, 14)));
}

fn person(check: u32) -> Person {
    Person {
        id: 1,
        name: "Anna".into(),
        month: 3,
        day: 14,
        year: Some(1996),
        check_in_days: check,
        last_contact: String::new(),
        added: "2026-12-01".into(),
        fired: vec![],
        last_nudge: String::new(),
    }
}

#[test]
fn each_milestone_is_told_once_per_year() {
    let mut people = vec![person(0)];
    let n = collect_due(&mut people, d(2027, 3, 7));
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].text, "Anna's birthday is in a week, turning 31.");
    assert!(collect_due(&mut people, d(2027, 3, 7)).is_empty()); // same day again
    let on = collect_due(&mut people, d(2027, 3, 14));
    assert_eq!(on[0].text, "Today is Anna's birthday, turning 31!");
    // next year they are told again
    assert_eq!(collect_due(&mut people, d(2028, 3, 7)).len(), 1);
    // names ending in s
    let mut p = vec![Person {
        name: "Chris".into(),
        year: None,
        ..person(0)
    }];
    assert_eq!(
        collect_due(&mut p, d(2027, 3, 13))[0].text,
        "Chris' birthday is tomorrow."
    );
}

#[test]
fn check_ins_come_after_the_quiet_days_and_not_every_day() {
    let mut p = person(14); // added 2026-12-01
    assert!(!check_in_due(&p, d(2026, 12, 14)));
    assert!(check_in_due(&p, d(2026, 12, 15)));
    let mut people = vec![p.clone()];
    let n = collect_due(&mut people, d(2026, 12, 15));
    assert_eq!(n[0].title, "Check in with Anna");
    assert!(collect_due(&mut people, d(2026, 12, 16)).is_empty()); // not nagged daily
    assert_eq!(collect_due(&mut people, d(2026, 12, 29)).len(), 1); // again after another 14 days
                                                                    // a logged contact resets the clock
    p.last_contact = "2026-12-14".into();
    assert!(!check_in_due(&p, d(2026, 12, 20)));
    assert!(check_in_due(&p, d(2026, 12, 28)));
    assert!(!check_in_due(&person(0), d(2030, 1, 1)));
}

#[test]
fn the_list_is_validated_stored_and_searched() {
    let dir = std::env::temp_dir().join(format!("homepod-bday-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = Birthdays::new_in(&dir);
    let today = d(2026, 12, 9);
    assert!(b.add("", 3, 14, None, 0, today).is_err());
    assert!(b.add("X", 2, 30, None, 0, today).is_err());
    assert!(b.add("X", 13, 1, None, 0, today).is_err());
    assert!(b.add("X", 3, 14, Some(2100), 0, today).is_err());
    assert!(b.add("X", 2, 29, Some(1997), 0, today).is_err()); // 1997 was not a leap year
    assert!(b.add("Leap", 2, 29, Some(1996), 0, today).is_ok());
    let anna = b.add("Anna Novak", 3, 14, Some(1996), 30, today).unwrap();
    assert_eq!(b.find("anna").unwrap().id, anna.id);
    assert!(b.find("zoltan").is_none());
    assert_eq!(
        b.update(
            anna.id,
            &serde_json::json!({"day": 15, "check_in_days": 7}),
            today
        )
        .unwrap()
        .day,
        15
    );
    assert!(b
        .update(anna.id, &serde_json::json!({"month": 2, "day": 31}), today)
        .is_err());
    assert_eq!(
        b.log_contact(anna.id, today).unwrap().last_contact,
        "2026-12-09"
    );
    assert_eq!(Birthdays::new_in(&dir).list().len(), 2);
    assert_eq!(
        b.briefing_line(d(2027, 3, 15)),
        "Today is Anna Novak's birthday."
    );
    assert_eq!(b.briefing_line(d(2027, 3, 16)), "");
    assert!(describe(&anna, d(2027, 3, 1)).starts_with("Anna Novak: 14 March (turns 31"));
    assert!(b.remove(anna.id).unwrap());
}
