//! Trips from the calendar (this week's events) and live flight delays from the airline data service.

use super::*;

impl TravelService {
    /// Add or refresh the trip of one calendar event.
    pub fn sync_calendar_event(
        &self,
        uid: &str,
        summary: &str,
        details: &str,
        start: DateTime<Local>,
    ) -> Result<bool> {
        let Some(parsed) = parse_trip(summary, details) else {
            return Ok(false);
        };
        let known = {
            let store = self.inner.lock().unwrap();
            if store.hidden_uids.iter().any(|u| u == uid) {
                return Ok(false);
            }
            store
                .trips
                .iter()
                .find(|t| t.cal_uid == uid)
                .map(|t| t.trip.clone())
        };
        let keep = |new: String, old: &str| if new.is_empty() { old.to_owned() } else { new };
        match known {
            Some(old) => {
                let patch = TripPatch {
                    depart: Some(start),
                    title: Some(summary.to_owned()),
                    terminal: Some(keep(parsed.terminal, &old.terminal)),
                    gate: Some(keep(parsed.gate, &old.gate)),
                    platform: Some(keep(parsed.platform, &old.platform)),
                    ..Default::default()
                };
                let unchanged = old.depart == start
                    && old.title == short(summary, 60)
                    && Some(&old.terminal) == patch.terminal.as_ref()
                    && Some(&old.gate) == patch.gate.as_ref()
                    && Some(&old.platform) == patch.platform.as_ref();
                if !unchanged {
                    self.edit(old.id, &patch)?;
                }
            }
            None => {
                let patch = TripPatch {
                    kind: Some(parsed.kind),
                    code: Some(parsed.code),
                    title: Some(summary.to_owned()),
                    origin: Some(parsed.origin),
                    destination: Some(parsed.destination),
                    depart: Some(start),
                    terminal: Some(parsed.terminal),
                    gate: Some(parsed.gate),
                    platform: Some(parsed.platform),
                    ..Default::default()
                };
                self.add(&patch, "calendar", uid)?;
            }
        }
        Ok(true)
    }
}

/// Read this week's calendar for trips. Without a reachable calendar this quietly does nothing.
pub async fn sync_calendar(st: &ServiceState) -> Result<usize> {
    let events = match calendar::fetch_events(&st.config, CalendarRange::Week).await {
        Ok(events) => events,
        Err(e) if calendar::is_not_configured(&e) => return Ok(0),
        Err(e) => return Err(e),
    };
    let now = Local::now();
    let mut found = 0;
    for e in events
        .iter()
        .filter(|e| !e.all_day && e.start > now - chrono::Duration::hours(1))
    {
        let details = format!("{} {}", e.description, e.location);
        if st
            .travel
            .sync_calendar_event(&e.uid, &e.summary, &details, e.start)?
        {
            found += 1;
        }
    }
    Ok(found)
}

/// Live delays for flights in the next 24 h (needs `AVIATIONSTACK_API_KEY`).
pub(super) async fn poll_flights(st: &ServiceState, http: &reqwest::Client, key: &str) {
    let now = Local::now();
    for mut trip in st.travel.list() {
        if trip.kind != "flight"
            || trip.code.is_empty()
            || trip.depart > now + chrono::Duration::hours(24)
            || trip.status == "Departed"
        {
            continue;
        }
        let resp = http
            .get("https://api.aviationstack.com/v1/flights")
            .query(&[("access_key", key), ("flight_iata", trip.code.as_str())])
            .send()
            .await;
        let Ok(resp) = resp else { return };
        let Ok(v) = resp.json::<Value>().await else {
            continue;
        };
        let id = trip.id;
        if apply_flight_json(&v, &mut trip) {
            st.travel.set_live(id, &trip);
        }
    }
}
