//! Tests of `routines`.

use super::*;

fn good_night() -> Routine {
    Routine {
        name: "Good night".into(),
        phrases: vec!["Good night!".into(), "bedtime".into()],
        actions: vec![
            Action::NightMode { on: true },
            Action::Brightness { percent: 10 },
            Action::Volume { percent: 25 },
            Action::SleepSound {
                kind: "rain".into(),
                minutes: 30,
            },
            Action::Alarm {
                time: "07:00".into(),
            },
            Action::Say {
                text: "Sleep well.".into(),
            },
        ],
    }
}

#[test]
fn routines_are_saved_as_toml_and_found_by_phrase() {
    let dir = std::env::temp_dir().join(format!("homepod-routines-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = RoutineService::new_in(&dir);
    assert!(svc.list().is_empty());
    svc.upsert(&good_night()).unwrap();

    let text = std::fs::read_to_string(dir.join("routines.toml")).unwrap();
    assert!(
        text.contains("[[routine]]") && text.contains("do = \"night_mode\""),
        "{text}"
    );

    let again = RoutineService::new_in(&dir);
    assert_eq!(again.list().len(), 1);
    assert_eq!(again.list()[0].phrases, ["good night", "bedtime"]);
    assert_eq!(again.find("Good night.").unwrap().name, "Good night");
    assert_eq!(
        again.find("okay good night homepod").unwrap().name,
        "Good night"
    );
    assert!(again
        .find("it was a good night out with all of my friends")
        .is_none());
    assert!(again.find("what time is it").is_none());

    // Same name replaces; another routine may not take the same phrase.
    let mut changed = good_night();
    changed.actions.truncate(1);
    again.upsert(&changed).unwrap();
    assert_eq!(again.list()[0].actions.len(), 1);
    let clash = Routine {
        name: "Other".into(),
        phrases: vec!["bedtime".into()],
        actions: vec![Action::NightMode { on: true }],
    };
    assert!(again.upsert(&clash).is_err());
    assert!(again.remove("good NIGHT").unwrap());
    assert!(!again.remove("good night").unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_routines_are_refused() {
    let dir = std::env::temp_dir().join(format!("homepod-routines-bad-{}", std::process::id()));
    let svc = RoutineService::new_in(&dir);
    let with = |actions: Vec<Action>| Routine {
        name: "X".into(),
        phrases: vec!["movie time".into()],
        actions,
    };
    assert!(svc.upsert(&with(vec![])).is_err());
    assert!(svc
        .upsert(&with(vec![Action::Brightness { percent: 0 }]))
        .is_err());
    assert!(svc
        .upsert(&with(vec![Action::Alarm {
            time: "7 am".into()
        }]))
        .is_err());
    assert!(svc
        .upsert(&with(vec![Action::SleepSound {
            kind: "whales".into(),
            minutes: 0
        }]))
        .is_err());
    assert!(svc
        .upsert(&Routine {
            name: "".into(),
            ..with(vec![Action::NightMode { on: true }])
        })
        .is_err());
    assert!(svc
        .upsert(&Routine {
            phrases: vec!["ok".into()],
            ..with(vec![Action::NightMode { on: true }])
        })
        .is_err());
    assert!(svc.list().is_empty());
    assert_eq!(alarm_time("23:45"), Some((23, 45)));
    let _ = std::fs::remove_dir_all(&dir);
}
