//! Today's calendar and tasks for the home card (#9) and the first-sight briefing (#15).
//!
//! "Tasks" are the things Homepot already knows you still have to do: reminders that have not
//! fired yet (soonest first), then unchecked shopping-list items.

use std::sync::Arc;
use std::time::Duration;

use crate::bus::{AgendaItem, Event};
use crate::services::calendar::{self, CalendarEvent, CalendarRange};
use crate::services::ServiceState;

pub fn agenda_items(events: &[CalendarEvent], use_24h: bool) -> Vec<AgendaItem> {
    let fmt = if use_24h { "%H:%M" } else { "%-I:%M %p" };
    events
        .iter()
        .map(|e| AgendaItem {
            time: if e.all_day {
                "All day".into()
            } else {
                e.start.format(fmt).to_string()
            },
            title: e.summary.clone(),
        })
        .collect()
}

pub fn tasks(st: &ServiceState, limit: usize) -> Vec<String> {
    let (_, _, mut reminders) = st.timers.list_all();
    reminders.retain(|r| !r.fired);
    reminders.sort_by_key(|r| r.at);
    let mut out: Vec<String> = reminders.into_iter().map(|r| r.text).collect();
    out.extend(
        st.lists
            .list_shopping()
            .into_iter()
            .filter(|i| !i.checked)
            .map(|i| format!("Buy {}", i.text)),
    );
    out.truncate(limit);
    out
}

/// Fetch today's events (empty when no calendar is set up or it cannot be reached) and emit the card.
pub async fn refresh(st: &ServiceState) {
    let use_24h = st.settings.snapshot().ui.use_24h;
    let events = match calendar::fetch_events(&st.config, CalendarRange::Today).await {
        Ok(ev) => agenda_items(&ev, use_24h),
        // No calendar address yet: say so on the card instead of showing an empty day.
        Err(e) if calendar::is_not_configured(&e) => vec![AgendaItem {
            time: "-".into(),
            title: "No calendar set up yet".into(),
        }],
        Err(_) => Vec::new(),
    };
    st.bus.emit(Event::Agenda {
        events,
        tasks: tasks(st, 6),
    });
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        loop {
            refresh(&st).await;
            // Slower on battery, not at all in School Carry Mode.
            crate::services::power_save::poll_sleep(Duration::from_secs(5 * 60)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};

    #[test]
    fn events_and_tasks_are_shaped_for_the_card() {
        let ev = |summary: &str, h: u32, all_day: bool| CalendarEvent {
            uid: String::new(),
            summary: summary.into(),
            start: Local.with_ymd_and_hms(2026, 12, 8, h, 30, 0).unwrap(),
            end: None,
            all_day,
            location: String::new(),
            description: String::new(),
        };
        let items = agenda_items(&[ev("Standup", 9, false), ev("Holiday", 0, true)], true);
        assert_eq!(
            items[0],
            AgendaItem {
                time: "09:30".into(),
                title: "Standup".into()
            }
        );
        assert_eq!(items[1].time, "All day");
        assert_eq!(
            agenda_items(&[ev("Lunch", 13, false)], false)[0].time,
            "1:30 PM"
        );
    }

    #[tokio::test]
    async fn tasks_are_open_reminders_then_shopping() {
        let dir = std::env::temp_dir().join(format!("homepot-agenda-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = ServiceState::new_for_test(
            crate::bus::Bus::new(),
            Arc::new(crate::config::Config::default()),
            dir.clone(),
        );
        let now = Local::now();
        st.timers
            .add_reminder("Call the bank", now + chrono::Duration::hours(3))
            .unwrap();
        st.timers
            .add_reminder("Water plants", now + chrono::Duration::hours(1))
            .unwrap();
        st.lists.add_shopping(&["milk".into()]).unwrap();
        assert_eq!(
            tasks(&st, 6),
            vec!["Water plants", "Call the bank", "Buy milk"]
        );
        assert_eq!(tasks(&st, 2).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
