//! "+ Reminder" on a meeting action item and the 09:00 time it is set for.

use std::sync::Arc;

use super::*;

/// "+ Reminder" on a meeting's action item: a reminder for the next 09:00.
pub fn add_meeting_reminder(st: &Arc<ServiceState>, id: &str, index: usize) {
    use crate::bus::Event;
    let Some(text) = st
        .meetings
        .summary(id)
        .and_then(|s| s.action_items.get(index).cloned())
    else {
        st.bus.emit(Event::Toast("That action item is gone".into()));
        return;
    };
    let at = next_nine_oclock(chrono::Local::now());
    match st.timers.add_reminder(&text, at) {
        Ok(_) => {
            st.bus.emit(Event::Toast(format!(
                "Reminder set for {}",
                at.format("%a %H:%M")
            )));
            let st2 = st.clone();
            st.rt.spawn(async move { agenda::refresh(&st2).await });
        }
        Err(e) => st.bus.emit(Event::Toast(format!("Reminder failed: {e}"))),
    }
}

/// The next time the clock shows 09:00 (today if it is still earlier, else tomorrow).
fn next_nine_oclock(now: chrono::DateTime<chrono::Local>) -> chrono::DateTime<chrono::Local> {
    use chrono::TimeZone;
    let nine = |date: chrono::NaiveDate| {
        chrono::Local
            .from_local_datetime(&date.and_hms_opt(9, 0, 0).expect("09:00 exists"))
            .earliest()
    };
    let today = now.date_naive();
    match nine(today) {
        Some(t) if t > now => t,
        _ => nine(today + chrono::Duration::days(1)).unwrap_or(now + chrono::Duration::days(1)),
    }
}
