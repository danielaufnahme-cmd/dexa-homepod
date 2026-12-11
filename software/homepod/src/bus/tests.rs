use super::command::Command;
use super::event::Event;
use super::hub::Bus;
use super::items::Ringing;
use super::pin::Pin;

#[test]
fn do_not_disturb_drops_nudges_and_banners_but_never_alarms_or_the_feed() {
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    bus.set_dnd(true);
    bus.emit(Event::HealthNudge("Stand up".into()));
    bus.emit(Event::MeetingSummaryReady {
        id: "m1".into(),
        title: "Plan".into(),
        duration_s: 60,
    });
    bus.emit(Event::Ringing(Some(Ringing::Alarm {
        id: 1,
        label: String::new(),
    })));
    bus.emit(Event::Timers(Vec::new()));
    bus.emit(Event::Notification {
        kind: "pc".into(),
        title: "Job".into(),
        text: "done".into(),
    });
    bus.emit(Event::HealthNudge(String::new()));
    bus.emit(Event::Toast("Volume 40%".into()));
    assert!(matches!(rx.try_recv(), Ok(Event::Ringing(Some(_)))));
    assert!(matches!(rx.try_recv(), Ok(Event::Timers(_))));
    assert!(
        matches!(rx.try_recv(), Ok(Event::Notification { .. })),
        "the feed still collects"
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        Event::HealthNudge(String::new()),
        "hiding a nudge is not an interruption"
    );
    assert!(matches!(rx.try_recv(), Ok(Event::Toast(_))));
    assert!(rx.try_recv().is_err());
    assert_eq!(bus.held_count(), 0, "dropped, not held for later");

    bus.set_dnd(false);
    bus.emit(Event::HealthNudge("Stand up".into()));
    assert_eq!(
        rx.try_recv().unwrap(),
        Event::HealthNudge("Stand up".into())
    );
}

#[test]
fn the_pin_never_shows_in_debug_output() {
    let c = Command::UnlockPin("4821".into());
    let s = format!("{c:?}");
    assert!(!s.contains("4821"), "{s}");
    assert!(s.contains("***"));
    assert_eq!(format!("{:?}", Pin::from("1234")), "***");
}
