//! Tests of `timers`.

use chrono::{Local, NaiveDate, TimeZone};

use super::*;

#[test]
fn timer_fires_and_snooze_adds_nine_minutes() {
    let dir = std::env::temp_dir().join(format!("homepod-timers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = TimerService::new_in(bus, dir.clone());

    let t = svc.add_timer(10, "Tea").unwrap();
    assert_eq!(svc.list_all().0.len(), 1);

    // Tick after ends_at -> fires Ringing::Timer
    let future = t.ends_at + chrono::Duration::seconds(1);
    svc.tick_at(future);
    assert!(svc.list_all().0.is_empty());

    let mut saw_ringing = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, Event::Ringing(Some(Ringing::Timer { .. }))) {
            saw_ringing = true;
        }
    }
    assert!(saw_ringing);

    svc.snooze().unwrap();
    let (timers, _, _) = svc.list_all();
    assert_eq!(timers.len(), 1);
    assert_eq!(timers[0].total_s, 540);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn alarms_switch_off_and_on_move_and_go_without_losing_settings() {
    let dir = std::env::temp_dir().join(format!("homepod-alarm-edit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = TimerService::new_in(bus.clone(), dir.clone());
    let a = svc.add_alarm(7, 0, "Work", true, true).unwrap();
    let b = svc.add_alarm(6, 30, "", false, false).unwrap();
    let views = |rx: &mut tokio::sync::broadcast::Receiver<Event>| {
        let mut last = None;
        while let Ok(ev) = rx.try_recv() {
            if let Event::Alarms(v) = ev {
                last = Some(v);
            }
        }
        last.expect("an Alarms event")
    };
    let v = views(&mut rx);
    assert_eq!(
        v.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![b.id, a.id],
        "sorted by time"
    );

    assert!(svc.set_alarm_enabled(a.id, false).unwrap());
    assert!(
        !views(&mut rx)
            .iter()
            .find(|x| x.id == a.id)
            .unwrap()
            .enabled
    );
    let kept = svc.list_all().1.into_iter().find(|x| x.id == a.id).unwrap();
    assert_eq!(
        (
            kept.label.as_str(),
            kept.music_query.as_deref(),
            kept.briefing,
            kept.repeat_daily
        ),
        ("Work", None, true, true)
    );

    assert!(svc.set_alarm_time(a.id, 8, 15).unwrap());
    let moved = svc.list_all().1.into_iter().find(|x| x.id == a.id).unwrap();
    assert_eq!(
        (
            moved.hour,
            moved.minute,
            moved.enabled,
            moved.last_fired_date
        ),
        (8, 15, true, None)
    );
    assert!(svc.set_alarm_time(a.id, 24, 0).is_err());
    assert!(!svc.set_alarm_time(999, 8, 0).unwrap());
    assert!(!svc.set_alarm_enabled(999, true).unwrap());

    assert!(svc.cancel_alarm(b.id).unwrap());
    assert_eq!(views(&mut rx).len(), 1);
    // Saved: a restart sees the same alarms.
    let again = TimerService::new_in(bus, dir.clone());
    assert_eq!(again.alarm_views().len(), 1);
    assert_eq!(
        (again.alarm_views()[0].hour, again.alarm_views()[0].minute),
        (8, 15)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_one_shot_alarm_switches_itself_off_and_only_an_alarm_dismissal_is_announced() {
    let dir = std::env::temp_dir().join(format!("homepod-alarm-fire-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = TimerService::new_in(bus, dir.clone());
    let a = svc.add_alarm(6, 45, "", false, false).unwrap();
    let at = Local
        .from_local_datetime(&Local::now().date_naive().and_hms_opt(6, 45, 5).unwrap())
        .earliest()
        .unwrap();
    svc.tick_at(at);
    let mut off = false;
    while let Ok(ev) = rx.try_recv() {
        if let Event::Alarms(v) = ev {
            off = v.iter().any(|x| x.id == a.id && !x.enabled);
        }
    }
    assert!(off, "the screen hears that the one-shot alarm is now off");
    svc.dismiss_ringing();
    let evs: Vec<Event> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(evs.contains(&Event::AlarmDismissed));

    let t = svc.add_timer(5, "Tea").unwrap();
    svc.tick_at(t.ends_at + chrono::Duration::seconds(1));
    while rx.try_recv().is_ok() {}
    svc.dismiss_ringing();
    let evs: Vec<Event> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(
        !evs.contains(&Event::AlarmDismissed),
        "a timer is not the morning alarm"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_next_alarm_is_the_soonest_switched_on_one() {
    use chrono::Datelike;
    let mk = |id, hour, minute, enabled| AlarmView {
        id,
        hour,
        minute,
        label: String::new(),
        repeat_daily: false,
        enabled,
    };
    let now = Local
        .from_local_datetime(
            &NaiveDate::from_ymd_opt(2026, 12, 9)
                .unwrap()
                .and_hms_opt(22, 30, 0)
                .unwrap(),
        )
        .earliest()
        .unwrap();
    assert!(next_alarm_at(&[], now).is_none());
    assert!(
        next_alarm_at(&[mk(1, 7, 0, false)], now).is_none(),
        "a switched-off alarm is not next"
    );
    let (at, a) = next_alarm_at(
        &[mk(1, 7, 0, true), mk(2, 23, 0, true), mk(3, 6, 0, false)],
        now,
    )
    .unwrap();
    assert_eq!(
        (a.id, at.day(), at.hour()),
        (2, 9, 23),
        "later tonight beats tomorrow morning"
    );
    let (at, a) = next_alarm_at(&[mk(1, 7, 0, true), mk(2, 22, 30, true)], now).unwrap();
    assert_eq!(
        (a.id, at.day()),
        (1, 10),
        "this very minute is already past: tomorrow"
    );
}

#[test]
fn sunrise_progress_ramps_and_resets_on_dismiss() {
    let dir = std::env::temp_dir().join(format!("homepod-sunrise-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = TimerService::new_in(bus, dir.clone());

    let now = Local::now();
    let target = now + chrono::Duration::seconds(300); // 5 min from now (mid-sunrise)
    let today_ndt = target
        .date_naive()
        .and_hms_opt(target.hour(), target.minute(), 0)
        .unwrap();
    let alarm_dt = Local.from_local_datetime(&today_ndt).earliest().unwrap();
    let mid_dt = alarm_dt - chrono::Duration::seconds(300);

    svc.add_alarm(
        target.hour() as u8,
        target.minute() as u8,
        "Wake up",
        false,
        false,
    )
    .unwrap();

    svc.tick_at(mid_dt);
    let mut saw_half = false;
    while let Ok(ev) = rx.try_recv() {
        if let Event::SunriseProgress(p) = ev {
            if (p - 0.5).abs() < 0.05 {
                saw_half = true;
            }
        }
    }
    assert!(saw_half);

    // Fire alarm -> sunrise 1.0, then dismiss -> resets to 0.0
    svc.tick_at(alarm_dt);
    svc.dismiss_ringing();
    let mut saw_zero = false;
    while let Ok(ev) = rx.try_recv() {
        if let Event::SunriseProgress(p) = ev {
            if p == 0.0 {
                saw_zero = true;
            }
        }
    }
    assert!(saw_zero);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn face_seen_reminder_fires_once_for_the_right_person() {
    let dir = std::env::temp_dir().join(format!("homepod-facerem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let mut commands = bus.subscribe_commands();
    let svc = TimerService::new_in(bus.clone(), dir.clone());
    let now = Local::now();

    svc.add_context_reminder(
        "Call the bank",
        ReminderTrigger::OnFaceSeen {
            user_name: Some("Ana".into()),
        },
        now,
    )
    .unwrap();
    svc.add_context_reminder(
        "Water the plants",
        ReminderTrigger::OnFaceSeen { user_name: None },
        now,
    )
    .unwrap();
    assert_eq!(svc.context_reminders().len(), 2);

    // The clock never fires them, however late it gets.
    svc.tick_at(now + chrono::Duration::days(3));
    assert_eq!(svc.context_reminders().len(), 2);

    // Somebody else: only the "anyone" reminder.
    let fired = svc.on_face_seen("Daniel", now);
    assert_eq!(
        fired.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        vec!["Water the plants"]
    );
    // Ana (any letter case): hers, and nothing twice.
    let fired = svc.on_face_seen("ana", now);
    assert_eq!(
        fired.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        vec!["Call the bank"]
    );
    assert!(
        svc.on_face_seen("Ana", now).is_empty(),
        "a delivered reminder does not repeat"
    );
    assert!(svc.context_reminders().is_empty());

    let mut shown = Vec::new();
    while let Ok(ev) = events.try_recv() {
        if let Event::Ringing(Some(Ringing::Reminder { text, .. })) = ev {
            shown.push(text);
        }
    }
    assert_eq!(
        shown,
        vec!["Water the plants".to_owned(), "Call the bank".to_owned()]
    );
    let mut spoken = Vec::new();
    while let Ok(c) = commands.try_recv() {
        if let Command::Speak(s) = c {
            spoken.push(s);
        }
    }
    assert_eq!(spoken.len(), 2);
    assert!(spoken[1].contains("Call the bank"));

    // Delivered state survives a restart.
    assert!(TimerService::new_in(bus, dir.clone())
        .context_reminders()
        .is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn next_morning_reminder_waits_for_the_start_hour() {
    let dir = std::env::temp_dir().join(format!("homepod-mornrem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = TimerService::new_in(Bus::new(), dir.clone());
    let day = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let at = |d: NaiveDate, h: u32, m: u32| {
        Local
            .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
            .earliest()
            .unwrap()
    };
    let next = day + chrono::Duration::days(1);

    // Set at 22:30 for "next morning from 6".
    let evening = at(day, 22, 30);
    let rem = svc
        .add_context_reminder(
            "Send the invoice",
            ReminderTrigger::OnNextMorningSight {
                user_name: None,
                start_hour: 6,
            },
            evening,
        )
        .unwrap();
    assert_eq!(rem.at, at(next, 6, 0));
    assert_eq!(
        next_hour_after(at(day, 1, 0), 6),
        at(day, 6, 0),
        "after midnight the same morning counts"
    );

    assert!(
        svc.on_face_seen("Daniel", at(day, 23, 10)).is_empty(),
        "still the same evening"
    );
    assert!(
        svc.on_face_seen("Daniel", at(next, 5, 59)).is_empty(),
        "before the start hour"
    );
    assert!(
        svc.on_face_seen("", at(next, 7, 0)).is_empty(),
        "an unknown face has no name"
    );
    assert_eq!(svc.on_face_seen("Daniel", at(next, 7, 12)).len(), 1);
    assert!(svc.on_face_seen("Daniel", at(next, 7, 13)).is_empty());

    // A reminder saved by an older version (no trigger) is a time reminder again.
    let old = r#"{"next_id":5,"timers":[],"alarms":[],"reminders":[{"id":4,"text":"Old","at":"2026-12-08T10:00:00+01:00","fired":false}]}"#;
    std::fs::write(dir.join("timers.json"), old).unwrap();
    let svc = TimerService::new_in(Bus::new(), dir.clone());
    let (_, _, reminders) = svc.list_all();
    assert_eq!(reminders[0].trigger, ReminderTrigger::Time(reminders[0].at));
    assert!(svc.cancel_reminder(4).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn morning_badge_detects_delivery_and_flight_keywords() {
    let d = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let dt = Local
        .from_local_datetime(&d.and_hms_opt(10, 0, 0).unwrap())
        .earliest()
        .unwrap();
    let items = vec![
        ReminderItem {
            id: 1,
            text: "Buy milk".into(),
            at: dt,
            fired: false,
            trigger: ReminderTrigger::Time(dt),
        },
        ReminderItem {
            id: 2,
            text: "Balík z Alzy".into(),
            at: dt,
            fired: false,
            trigger: ReminderTrigger::Time(dt),
        },
    ];
    let badge = morning_badge_for_reminders(&items, d).unwrap();
    assert!(badge.contains("Balík z Alzy"));

    // "let" should only match whole word, not "omlet"
    let non_match = vec![ReminderItem {
        id: 3,
        text: "Make omelet".into(),
        at: dt,
        fired: false,
        trigger: ReminderTrigger::Time(dt),
    }];
    assert!(morning_badge_for_reminders(&non_match, d).is_none());

    let flight = vec![ReminderItem {
        id: 4,
        text: "Let do Londýna".into(),
        at: dt,
        fired: false,
        trigger: ReminderTrigger::Time(dt),
    }];
    assert!(morning_badge_for_reminders(&flight, d)
        .unwrap()
        .contains("✈"));
}
