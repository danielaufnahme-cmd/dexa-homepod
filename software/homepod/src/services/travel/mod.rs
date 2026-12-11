//! #U4 Live flight, train & traffic board.
//!
//! Trips come from the calendar (events with a flight number such as `FR1234`, a train such as
//! `ICE 592`, or a travel word in the title) or are added by hand (voice tool, Web Panel). They are
//! kept in `<data_dir>/state/travel.json` together with the "leave by" settings.
//!
//! "Leave by" = departure + delay − check-in buffer − the way there. The way there is made longer
//! in weekday rush hours (`rush_hour_extra_pct`); there is no live traffic source on the device.
//! Live flight delays are read only when an `AVIATIONSTACK_API_KEY` secret is set; otherwise delays
//! are whatever the calendar, the voice tool or the panel say.
//!
//! Calendar text is data only: it is searched for codes and place names, never run.

mod calendar_sync;
mod codes;
mod leave_by;
mod route;
mod spoken;
mod tick;
mod trips;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Command, Event, TripItem};
use crate::services::calendar::{self, CalendarRange};
use crate::services::ServiceState;

const TICK_EVERY: Duration = Duration::from_secs(30);
const CALENDAR_EVERY: Duration = Duration::from_secs(15 * 60);
const FLIGHT_POLL_EVERY: Duration = Duration::from_secs(15 * 60);
/// A trip leaves the board this long after it departed.
const KEEP_AFTER_DEPARTURE_H: i64 = 6;

/// The "leave by" settings: buffers, travel time and rush-hour factor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TravelSettings {
    /// Be at the airport this long before a flight.
    pub flight_buffer_min: u32,
    pub train_buffer_min: u32,
    pub trip_buffer_min: u32,
    /// The way from home to the airport or station without traffic.
    pub travel_min: u32,
    /// Extra time on the road in weekday rush hours (07–09 and 16–19), in percent.
    pub rush_hour_extra_pct: u32,
    /// "Leave in N minutes" heads-up before the leave-by time.
    pub heads_up_min: u32,
    /// Speak the alerts (they always show on screen).
    pub speak: bool,
}

impl Default for TravelSettings {
    fn default() -> Self {
        Self {
            flight_buffer_min: 120,
            train_buffer_min: 15,
            trip_buffer_min: 10,
            travel_min: 30,
            rush_hour_extra_pct: 35,
            heads_up_min: 15,
            speak: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tracked {
    trip: TripItem,
    /// This trip's own way-there minutes (None = the setting).
    #[serde(default)]
    travel_min: Option<u32>,
    /// Calendar event UID ("" = added by hand).
    #[serde(default)]
    cal_uid: String,
    #[serde(default)]
    warned_soon: bool,
    #[serde(default)]
    warned_leave: bool,
    /// The delay that was last announced.
    #[serde(default)]
    announced_delay: i32,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    next_id: u64,
    #[serde(default)]
    settings: TravelSettings,
    #[serde(default)]
    trips: Vec<Tracked>,
    /// Calendar trips removed by hand: they are not added again.
    #[serde(default)]
    hidden_uids: Vec<String>,
}

/// Fields for a new or changed trip. `None` = leave as it is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TripPatch {
    pub kind: Option<String>,
    pub code: Option<String>,
    pub title: Option<String>,
    pub origin: Option<String>,
    pub destination: Option<String>,
    pub depart: Option<DateTime<Local>>,
    pub terminal: Option<String>,
    pub gate: Option<String>,
    pub platform: Option<String>,
    pub delay_min: Option<i32>,
    pub cancelled: Option<bool>,
    pub travel_min: Option<u32>,
}

/// The tracked trips and their settings, persisted in `state/travel.json`.
pub struct TravelService {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<Store>,
}

fn short(s: &str, max: usize) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

fn describe(t: &TripItem) -> String {
    let what = if t.code.is_empty() {
        t.title.clone()
    } else {
        t.code.clone()
    };
    if t.destination.is_empty() || what.contains(&t.destination) {
        what
    } else {
        format!("{what} to {}", t.destination)
    }
}

impl TravelService {
    /// Load (or create) the store in `data_dir`.
    pub fn new_in(bus: Bus, data_dir: &std::path::Path) -> Self {
        let path = data_dir.join("state").join("travel.json");
        let mut store: Store = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        store.next_id = store
            .next_id
            .max(store.trips.iter().map(|t| t.trip.id).max().unwrap_or(0) + 1);
        Self {
            bus,
            path,
            inner: Mutex::new(store),
        }
    }

    fn persist(&self, store: &Store) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    /// The current settings.
    pub fn settings(&self) -> TravelSettings {
        self.inner.lock().unwrap().settings.clone()
    }

    /// Change settings from a JSON object with any of the `TravelSettings` fields.
    pub fn set_settings(&self, patch: &Value) -> Result<TravelSettings> {
        let mut store = self.inner.lock().unwrap();
        let mut merged = serde_json::to_value(&store.settings)?;
        if let (Some(m), Some(p)) = (merged.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                if m.contains_key(k) {
                    m.insert(k.clone(), v.clone());
                }
            }
        }
        let mut s: TravelSettings = serde_json::from_value(merged)
            .map_err(|e| anyhow::anyhow!("invalid travel settings: {e}"))?;
        s.flight_buffer_min = s.flight_buffer_min.min(360);
        s.train_buffer_min = s.train_buffer_min.min(180);
        s.trip_buffer_min = s.trip_buffer_min.min(180);
        s.travel_min = s.travel_min.min(600);
        s.rush_hour_extra_pct = s.rush_hour_extra_pct.min(300);
        s.heads_up_min = s.heads_up_min.clamp(1, 120);
        store.settings = s.clone();
        for t in &mut store.trips {
            t.trip.leave_by = leave_by(
                t.trip.depart,
                t.trip.delay_min,
                &t.trip.kind,
                t.travel_min.unwrap_or(s.travel_min),
                &s,
            );
        }
        self.persist(&store)?;
        drop(store);
        self.emit();
        Ok(s)
    }

    /// Soonest first.
    pub fn list(&self) -> Vec<TripItem> {
        let mut trips: Vec<TripItem> = self
            .inner
            .lock()
            .unwrap()
            .trips
            .iter()
            .map(|t| t.trip.clone())
            .collect();
        trips.sort_by_key(|t| t.depart);
        trips
    }

    /// Send the trip list to the screen.
    pub fn emit(&self) {
        self.bus.emit(Event::TravelUpdated(self.list()));
    }
}

pub use calendar_sync::sync_calendar;
pub use codes::{parse_flight_code, parse_train_code};
pub use leave_by::{apply_flight_json, countdown_text, leave_by};
pub use route::parse_trip;
pub use spoken::spoken_list;
pub use tick::spawn;

#[cfg(test)]
mod tests;
