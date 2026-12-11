//! Adding, editing, finding and removing tracked trips.

use super::leave_by::status_text;
use super::*;

impl TravelService {
    fn apply_patch(t: &mut Tracked, p: &TripPatch, s: &TravelSettings, now: DateTime<Local>) {
        let trip = &mut t.trip;
        if let Some(k) = p
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|k| matches!(*k, "flight" | "train" | "trip"))
        {
            trip.kind = k.into();
        }
        if let Some(v) = &p.code {
            trip.code = short(v, 12).to_uppercase();
        }
        if let Some(v) = &p.title {
            trip.title = short(v, 60);
        }
        if let Some(v) = &p.origin {
            trip.origin = short(v, 40);
        }
        if let Some(v) = &p.destination {
            trip.destination = short(v, 40);
        }
        if let Some(v) = p.depart {
            trip.depart = v;
        }
        if let Some(v) = &p.terminal {
            trip.terminal = short(v, 6);
        }
        if let Some(v) = &p.gate {
            trip.gate = short(v, 6);
        }
        if let Some(v) = &p.platform {
            trip.platform = short(v, 6);
        }
        if let Some(v) = p.delay_min {
            trip.delay_min = v.clamp(0, 24 * 60);
        }
        if let Some(v) = p.travel_min {
            t.travel_min = Some(v.min(600));
        }
        match p.cancelled {
            Some(true) => trip.status = "Cancelled".into(),
            Some(false) => trip.status = status_text(trip.delay_min),
            None if trip.status != "Cancelled" => trip.status = status_text(trip.delay_min),
            None => {}
        }
        let new_leave = leave_by(
            trip.depart,
            trip.delay_min,
            &trip.kind,
            t.travel_min.unwrap_or(s.travel_min),
            s,
        );
        if new_leave != trip.leave_by {
            trip.leave_by = new_leave;
            // A later leave-by time arms the alerts again.
            if now < new_leave {
                t.warned_leave = false;
                t.warned_soon = now >= new_leave - chrono::Duration::minutes(s.heads_up_min as i64)
                    && t.warned_soon;
            }
        }
        if trip.title.is_empty() {
            trip.title = match (trip.code.is_empty(), trip.destination.is_empty()) {
                (false, false) => format!("{} to {}", trip.code, trip.destination),
                (false, true) => trip.code.clone(),
                (true, false) => format!("Trip to {}", trip.destination),
                (true, true) => "Trip".into(),
            };
        }
    }

    /// Track a new trip. `depart` is required.
    pub fn add(&self, patch: &TripPatch, source: &str, cal_uid: &str) -> Result<TripItem> {
        let depart = patch
            .depart
            .ok_or_else(|| anyhow::anyhow!("A departure time is required"))?;
        let now = Local::now();
        let mut store = self.inner.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let mut tracked = Tracked {
            trip: TripItem {
                id,
                kind: "trip".into(),
                code: String::new(),
                title: String::new(),
                origin: String::new(),
                destination: String::new(),
                depart,
                terminal: String::new(),
                gate: String::new(),
                platform: String::new(),
                delay_min: 0,
                status: "On time".into(),
                leave_by: depart,
                source: source.to_owned(),
            },
            travel_min: None,
            cal_uid: cal_uid.to_owned(),
            warned_soon: false,
            warned_leave: false,
            announced_delay: 0,
        };
        let settings = store.settings.clone();
        Self::apply_patch(&mut tracked, patch, &settings, now);
        // A delay known from the start is part of the trip, not news.
        tracked.announced_delay = tracked.trip.delay_min;
        let trip = tracked.trip.clone();
        store.trips.push(tracked);
        self.persist(&store)?;
        drop(store);
        self.emit();
        Ok(trip)
    }

    /// Change a trip. `Ok(None)` = no such trip.
    pub fn edit(&self, id: u64, patch: &TripPatch) -> Result<Option<TripItem>> {
        let now = Local::now();
        let mut store = self.inner.lock().unwrap();
        let settings = store.settings.clone();
        let Some(t) = store.trips.iter_mut().find(|t| t.trip.id == id) else {
            return Ok(None);
        };
        Self::apply_patch(t, patch, &settings, now);
        let trip = t.trip.clone();
        self.persist(&store)?;
        drop(store);
        self.emit();
        self.tick_at(now);
        Ok(Some(trip))
    }

    /// The trip with this id, or the one whose code matches ("fr1234", "FR 1234").
    pub fn find(&self, id: Option<u64>, code: &str) -> Option<TripItem> {
        let norm = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_uppercase()
        };
        let code = norm(code);
        self.list()
            .into_iter()
            .find(|t| Some(t.id) == id || (!code.is_empty() && norm(&t.code) == code))
    }

    /// Remove a trip. `Ok(false)` = no such trip.
    pub fn remove(&self, id: u64) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let Some(pos) = store.trips.iter().position(|t| t.trip.id == id) else {
            return Ok(false);
        };
        let gone = store.trips.remove(pos);
        if !gone.cal_uid.is_empty() {
            store.hidden_uids.push(gone.cal_uid);
            let extra = store.hidden_uids.len().saturating_sub(200);
            store.hidden_uids.drain(..extra);
        }
        self.persist(&store)?;
        drop(store);
        self.emit();
        Ok(true)
    }
}
