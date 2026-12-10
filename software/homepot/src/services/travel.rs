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

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Datelike, Local, Timelike};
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

/// IATA airline codes that count as a flight number prefix.
const AIRLINES: &[&str] = &[
    "FR", "IB", "LH", "BA", "AF", "KL", "U2", "W6", "VY", "UX", "TP", "AZ", "LX", "OS", "SN", "SK",
    "AY", "DY", "D8", "TK", "PC", "EK", "QR", "EY", "AA", "DL", "UA", "AC", "OK", "QS", "LO", "RO",
    "FB", "JU", "OU", "A3", "EI", "EW", "DE", "X3", "4U", "HV", "TO", "V7", "I2", "NT", "YW", "LS",
    "BY", "W4", "W9", "RK", "WK", "XQ", "PS", "BT", "FI", "LG", "KM", "MS", "ET", "SQ", "CX", "QF",
    "NH", "JL", "KE", "OZ", "AI", "TG", "MH", "BR", "CI", "CA", "MU", "CZ", "WN", "B6", "AS", "F9",
    "NK", "WS", "AM", "LA", "AV", "CM", "G3", "AR", "NZ", "VS",
];

/// Train categories written exactly like this…
const TRAIN_EXACT: &[&str] = &[
    "IC", "EC", "RJ", "EN", "NJ", "RE", "RB", "SC", "LE", "IR", "Ex", "Os", "Sp", "R",
];
/// …and the longer ones in any letter case.
const TRAIN_ANY_CASE: &[&str] = &[
    "ICE", "ECE", "RJX", "TGV", "AVE", "AVLO", "IRE", "EST", "THA", "ALVIA", "TALGO",
];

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

// ------------------------------------------------------------------ parsing

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect()
}

fn is_digits(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
}

/// A flight number in the text: `FR1234`, `IB 3456`, `LH1120` → "FR1234". Airline codes must be
/// in capitals and known, so "at 1500" or "to 2026" are not flights.
pub fn parse_flight_code(text: &str) -> Option<String> {
    let w = words(text);
    for (i, tok) in w.iter().enumerate() {
        if !tok.is_ascii() {
            continue;
        }
        if AIRLINES.contains(tok) && w.get(i + 1).is_some_and(|n| is_digits(n, 4)) {
            return Some(format!("{tok}{}", w[i + 1]));
        }
        if tok.len() >= 3
            && tok.len() <= 6
            && AIRLINES.contains(&&tok[..2])
            && is_digits(&tok[2..], 4)
        {
            return Some((*tok).to_owned());
        }
    }
    None
}

/// A train in the text: `ICE 592`, `RJ71`, `AVE 3142`, `Ex 142` → "ICE 592".
pub fn parse_train_code(text: &str) -> Option<String> {
    let category = |s: &str| -> Option<String> {
        if TRAIN_EXACT.contains(&s) {
            return Some(s.to_owned());
        }
        let up = s.to_uppercase();
        TRAIN_ANY_CASE.contains(&up.as_str()).then_some(up)
    };
    let w = words(text);
    for (i, tok) in w.iter().enumerate() {
        if !tok.is_ascii() {
            continue;
        }
        if let (Some(cat), Some(num)) = (category(tok), w.get(i + 1)) {
            // A lone "R" needs a real train number, not "R 2".
            if is_digits(num, 5) && (cat != "R" || num.len() >= 3) {
                return Some(format!("{cat} {num}"));
            }
        }
        let split = tok.find(|c: char| c.is_ascii_digit()).unwrap_or(tok.len());
        if split >= 2 && split < tok.len() && is_digits(&tok[split..], 5) {
            if let Some(cat) = category(&tok[..split]) {
                return Some(format!("{cat} {}", &tok[split..]));
            }
        }
    }
    None
}

fn has_word(lower: &str, list: &[&str]) -> bool {
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|t| list.contains(&t))
}

fn is_place_word(w: &str) -> bool {
    let first_upper = w.chars().next().is_some_and(char::is_uppercase);
    let lower = w.to_lowercase();
    first_upper
        && !w.chars().any(|c| c.is_ascii_digit())
        && ![
            "flight", "flug", "vuelo", "let", "train", "zug", "tren", "vlak", "trip", "reise",
            "viaje", "terminal", "gate", "platform", "gleis",
        ]
        .contains(&lower.as_str())
        && !AIRLINES.contains(&w)
        && !TRAIN_EXACT.contains(&w)
        && !TRAIN_ANY_CASE.contains(&w.to_uppercase().as_str())
}

/// Up to three place words at the end of `text` (walking backwards).
fn place_before(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for w in text.split_whitespace().rev() {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() || !is_place_word(w) || out.len() == 3 {
            break;
        }
        out.push(w);
    }
    out.reverse();
    out.join(" ")
}

/// Up to three place words at the start of `text`.
fn place_after(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for raw in text.split_whitespace() {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() || !is_place_word(w) || out.len() == 3 {
            break;
        }
        out.push(w);
        if raw.ends_with(|c: char| matches!(c, ',' | '.' | ';' | ')' | ':')) {
            break;
        }
    }
    out.join(" ")
}

/// Origin and destination: "Prague → Madrid", "PRG-MAD", "from Prague to Madrid", "nach Wien".
pub fn parse_route(text: &str) -> (String, String) {
    for arrow in ["→", "➝", "->", " – ", " — ", " - "] {
        if let Some(p) = text.find(arrow) {
            let (a, b) = (
                place_before(&text[..p]),
                place_after(&text[p + arrow.len()..]),
            );
            if !a.is_empty() && !b.is_empty() {
                return (a, b);
            }
        }
    }
    // Airport codes: PRG-MAD
    for tok in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')')) {
        if let Some((a, b)) = tok.split_once(['-', '–', '/']) {
            let code = |s: &str| s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase());
            if code(a) && code(b) {
                return (a.to_owned(), b.to_owned());
            }
        }
    }
    for (from, to) in [
        (" from ", " to "),
        (" von ", " nach "),
        (" de ", " a "),
        (" z ", " do "),
        (" ab ", " nach "),
    ] {
        let padded = format!(" {text} ");
        if let Some(pf) = padded.find(from) {
            let rest = &padded[pf + from.len()..];
            if let Some(pt) = rest.find(to) {
                let (a, b) = (
                    place_after(&rest[..pt]),
                    place_after(&rest[pt + to.len()..]),
                );
                if !a.is_empty() && !b.is_empty() {
                    return (a, b);
                }
            }
        }
    }
    for to in [" to ", " nach ", " do "] {
        if let Some(p) = text.find(to) {
            let b = place_after(&text[p + to.len()..]);
            if !b.is_empty() {
                return (String::new(), b);
            }
        }
    }
    (String::new(), String::new())
}

/// The short value after one of `keys` ("gate b14" → "B14").
fn value_after(text: &str, keys: &[&str]) -> String {
    let w = words(text);
    for (i, tok) in w.iter().enumerate() {
        if keys.contains(&tok.to_lowercase().as_str()) {
            if let Some(v) = w
                .get(i + 1)
                .filter(|v| v.len() <= 4 && v.chars().any(|c| c.is_ascii_digit()))
            {
                return v.to_uppercase();
            }
        }
    }
    String::new()
}

/// What a calendar event (or a sentence) says about a trip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedTrip {
    pub kind: String,
    pub code: String,
    pub origin: String,
    pub destination: String,
    pub terminal: String,
    pub gate: String,
    pub platform: String,
}

/// Is this calendar event a trip? `summary` decides; `details` (description, location) only add facts.
pub fn parse_trip(summary: &str, details: &str) -> Option<ParsedTrip> {
    let lower = summary.to_lowercase();
    let all = format!("{summary} {details}");
    let flight_word = has_word(
        &lower,
        &["flight", "flug", "vuelo", "let", "letadlo", "abflug"],
    );
    let train_word = has_word(&lower, &["train", "zug", "tren", "vlak", "bahn", "railjet"]);
    let trip_word = has_word(
        &lower,
        &[
            "trip", "journey", "reise", "viaje", "výlet", "cesta", "bus", "ferry", "fähre",
        ],
    );

    let (kind, code) = if let Some(code) = parse_flight_code(summary) {
        ("flight", code)
    } else if let Some(code) = parse_train_code(summary) {
        ("train", code)
    } else if flight_word {
        ("flight", parse_flight_code(details).unwrap_or_default())
    } else if train_word {
        ("train", parse_train_code(details).unwrap_or_default())
    } else if trip_word {
        ("trip", String::new())
    } else {
        return None;
    };
    let (mut origin, mut destination) = parse_route(summary);
    if destination.is_empty() {
        (origin, destination) = parse_route(details);
    }
    Some(ParsedTrip {
        kind: kind.into(),
        code,
        origin,
        destination,
        terminal: value_after(&all, &["terminal"]),
        gate: value_after(&all, &["gate", "flugsteig", "puerta"]),
        platform: value_after(
            &all,
            &[
                "platform",
                "gleis",
                "andén",
                "anden",
                "nástupiště",
                "nastupiste",
                "track",
                "voie",
                "bahnsteig",
            ],
        ),
    })
}

// ------------------------------------------------------------------ leave-by maths

/// How much longer the road takes at `when`: weekday rush hours cost `extra_pct` percent more.
pub fn traffic_factor(when: DateTime<Local>, extra_pct: u32) -> f32 {
    let weekday = when.weekday().number_from_monday() <= 5;
    let rush = matches!(when.hour(), 7..=8 | 16..=18);
    if weekday && rush {
        1.0 + extra_pct as f32 / 100.0
    } else {
        1.0
    }
}

/// When to leave home for a trip.
pub fn leave_by(
    depart: DateTime<Local>,
    delay_min: i32,
    kind: &str,
    travel_min: u32,
    s: &TravelSettings,
) -> DateTime<Local> {
    let buffer = match kind {
        "flight" => s.flight_buffer_min,
        "train" => s.train_buffer_min,
        _ => s.trip_buffer_min,
    };
    let be_there = depart + chrono::Duration::minutes(delay_min.max(0) as i64)
        - chrono::Duration::minutes(buffer as i64);
    // Traffic is judged for the time you would be on the road.
    let on_road = be_there - chrono::Duration::minutes(travel_min as i64);
    let road = (travel_min as f32 * traffic_factor(on_road, s.rush_hour_extra_pct)).round() as i64;
    be_there - chrono::Duration::minutes(road)
}

/// "Leave in 1 h 25 min" | "Leave in 12 min" | "Leave now" | "Should have left 8 min ago".
pub fn countdown_text(leave_by: DateTime<Local>, now: DateTime<Local>) -> String {
    let mins = (leave_by - now).num_seconds().div_euclid(60);
    match mins {
        m if m >= 24 * 60 => format!("Leave {}", leave_by.format("%a %H:%M")),
        m if m >= 60 => format!("Leave in {} h {:02} min", m / 60, m % 60),
        m if m >= 1 => format!("Leave in {m} min"),
        m if m >= -1 => "Leave now".into(),
        m => format!("Should have left {} min ago", -m),
    }
}

fn status_text(delay_min: i32) -> String {
    if delay_min > 0 {
        format!("Delayed {delay_min} min")
    } else {
        "On time".into()
    }
}

/// Take delay, terminal and gate from an aviationstack `/v1/flights` answer. True = something changed.
pub fn apply_flight_json(v: &Value, trip: &mut TripItem) -> bool {
    let Some(flight) = v
        .get("data")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    else {
        return false;
    };
    let before = trip.clone();
    let dep = &flight["departure"];
    if let Some(d) = dep.get("delay").and_then(Value::as_i64) {
        trip.delay_min = d.clamp(0, 24 * 60) as i32;
    }
    let short = |key: &str| {
        dep.get(key)
            .and_then(Value::as_str)
            .map(|s| s.trim().chars().take(6).collect::<String>())
            .filter(|s| !s.is_empty())
    };
    if let Some(t) = short("terminal") {
        trip.terminal = t;
    }
    if let Some(g) = short("gate") {
        trip.gate = g;
    }
    trip.status = match flight.get("flight_status").and_then(Value::as_str) {
        Some("cancelled") => "Cancelled".into(),
        _ => status_text(trip.delay_min),
    };
    *trip != before
}

// ------------------------------------------------------------------ service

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

    pub fn emit(&self) {
        self.bus.emit(Event::TravelUpdated(self.list()));
    }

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

    fn alert(&self, text: String, speak: bool) {
        self.bus.emit(Event::WakeScreen);
        self.bus.emit(Event::Toast(text.clone()));
        if speak {
            self.bus.send(Command::Speak(text));
        }
    }

    /// Departed trips leave the board, statuses follow the clock, and due alerts go out once.
    pub fn tick_at(&self, now: DateTime<Local>) {
        let mut alerts: Vec<String> = Vec::new();
        let mut changed = false;
        let speak;
        {
            let mut store = self.inner.lock().unwrap();
            let s = store.settings.clone();
            speak = s.speak;
            let before = store.trips.len();
            store.trips.retain(|t| {
                now < t.trip.depart
                    + chrono::Duration::minutes(t.trip.delay_min as i64)
                    + chrono::Duration::hours(KEEP_AFTER_DEPARTURE_H)
            });
            changed |= store.trips.len() != before;

            for t in &mut store.trips {
                let departs = t.trip.depart + chrono::Duration::minutes(t.trip.delay_min as i64);
                let name = describe(&t.trip);
                if t.trip.status == "Cancelled" {
                    continue;
                }
                if now >= departs {
                    if t.trip.status != "Departed" {
                        t.trip.status = "Departed".into();
                        changed = true;
                    }
                    continue;
                }
                if t.trip.delay_min != t.announced_delay {
                    alerts.push(if t.trip.delay_min > 0 {
                        format!(
                            "{name} is delayed {} minutes. Leave by {}.",
                            t.trip.delay_min,
                            t.trip.leave_by.format("%H:%M")
                        )
                    } else {
                        format!(
                            "{name} is back on time. Leave by {}.",
                            t.trip.leave_by.format("%H:%M")
                        )
                    });
                    t.announced_delay = t.trip.delay_min;
                    changed = true;
                }
                if now >= t.trip.leave_by {
                    if !t.warned_leave {
                        t.warned_leave = true;
                        t.warned_soon = true;
                        alerts.push(format!("Time to leave for {name}."));
                        changed = true;
                    }
                } else if now >= t.trip.leave_by - chrono::Duration::minutes(s.heads_up_min as i64)
                    && !t.warned_soon
                {
                    t.warned_soon = true;
                    let mins = ((t.trip.leave_by - now).num_seconds() as f64 / 60.0).ceil() as i64;
                    alerts.push(format!("Leave in {mins} minutes for {name}."));
                    changed = true;
                }
            }
            if changed {
                let _ = self.persist(&store);
            }
        }
        // The countdown on the card follows the clock, so the board is re-sent on every tick.
        self.emit();
        for a in alerts {
            self.alert(a, speak);
        }
    }

    fn set_live(&self, id: u64, live: &TripItem) {
        let patch = TripPatch {
            delay_min: Some(live.delay_min),
            terminal: Some(live.terminal.clone()),
            gate: Some(live.gate.clone()),
            cancelled: Some(live.status == "Cancelled"),
            ..Default::default()
        };
        if let Err(e) = self.edit(id, &patch) {
            tracing::warn!("travel: live update not saved: {e:#}");
        }
    }
}

/// One line per trip, for the voice tool.
pub fn spoken_list(trips: &[TripItem], now: DateTime<Local>) -> String {
    if trips.is_empty() {
        return "No trips are being tracked.".into();
    }
    trips
        .iter()
        .map(|t| {
            let mut line = format!(
                "#{} {}: departs {}",
                t.id,
                describe(t),
                t.depart.format("%a %-d %b %H:%M")
            );
            if !t.origin.is_empty() {
                line.push_str(&format!(" from {}", t.origin));
            }
            for (name, v) in [
                ("terminal", &t.terminal),
                ("gate", &t.gate),
                ("platform", &t.platform),
            ] {
                if !v.is_empty() {
                    line.push_str(&format!(", {name} {v}"));
                }
            }
            line.push_str(&format!(
                ". {}. {}.",
                t.status,
                countdown_text(t.leave_by, now)
            ));
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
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
async fn poll_flights(st: &ServiceState, http: &reqwest::Client, key: &str) {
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

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .ok();
        let key = st
            .config
            .secret("AVIATIONSTACK_API_KEY")
            .filter(|k| !k.is_empty());
        let mut ticker = tokio::time::interval(TICK_EVERY);
        let mut last_calendar: Option<std::time::Instant> = None;
        let mut last_flights: Option<std::time::Instant> = None;
        loop {
            ticker.tick().await;
            if last_calendar.map_or(true, |t| t.elapsed() >= CALENDAR_EVERY) {
                last_calendar = Some(std::time::Instant::now());
                if let Err(e) = sync_calendar(&st).await {
                    tracing::debug!("travel: calendar sync skipped: {e:#}");
                }
            }
            if let (Some(http), Some(key)) = (&http, &key) {
                if last_flights.map_or(true, |t| t.elapsed() >= FLIGHT_POLL_EVERY) {
                    last_flights = Some(std::time::Instant::now());
                    poll_flights(&st, http, key).await;
                }
            }
            st.travel.tick_at(Local::now());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .earliest()
            .unwrap()
    }

    #[test]
    fn flight_and_train_codes_are_found() {
        assert_eq!(
            parse_flight_code("Flight FR1234 to Madrid").as_deref(),
            Some("FR1234")
        );
        assert_eq!(
            parse_flight_code("IB 3456 MAD-PRG").as_deref(),
            Some("IB3456")
        );
        assert_eq!(parse_flight_code("LH1120").as_deref(), Some("LH1120"));
        assert_eq!(parse_flight_code("Meet at 1500 to plan 2026"), None);
        assert_eq!(parse_flight_code("Dinner with fr1234 fans"), None);
        assert_eq!(parse_flight_code("Room XX123"), None);

        assert_eq!(
            parse_train_code("ICE 592 nach Berlin").as_deref(),
            Some("ICE 592")
        );
        assert_eq!(
            parse_train_code("RJ71 Praha - Wien").as_deref(),
            Some("RJ 71")
        );
        assert_eq!(
            parse_train_code("tren ave 3142").as_deref(),
            Some("AVE 3142")
        );
        assert_eq!(
            parse_train_code("Ex 142 Ostravan").as_deref(),
            Some("Ex 142")
        );
        assert_eq!(parse_train_code("R 2 D2"), None);
        assert_eq!(parse_train_code("Team sync"), None);
    }

    #[test]
    fn calendar_events_become_trips() {
        let t = parse_trip("Flight FR1234 Prague → Madrid", "Terminal 2, Gate B14").unwrap();
        assert_eq!((t.kind.as_str(), t.code.as_str()), ("flight", "FR1234"));
        assert_eq!(
            (t.origin.as_str(), t.destination.as_str()),
            ("Prague", "Madrid")
        );
        assert_eq!((t.terminal.as_str(), t.gate.as_str()), ("2", "B14"));

        let t = parse_trip("IB3456 MAD-PRG", "").unwrap();
        assert_eq!((t.origin.as_str(), t.destination.as_str()), ("MAD", "PRG"));

        let t = parse_trip("Zug nach Wien", "ICE 592, Gleis 7").unwrap();
        assert_eq!(
            (t.kind.as_str(), t.code.as_str(), t.platform.as_str()),
            ("train", "ICE 592", "7")
        );
        assert_eq!(t.destination, "Wien");

        let t = parse_trip("Train from Prague to Brno", "").unwrap();
        assert_eq!(
            (t.origin.as_str(), t.destination.as_str()),
            ("Prague", "Brno")
        );

        assert_eq!(parse_trip("Trip to Lisbon", "").unwrap().kind, "trip");
        assert!(parse_trip("Dentist", "Gate code 4812").is_none());
        // Words in the description alone never make a trip.
        assert!(parse_trip("Lunch", "Talk about the flight FR1234").is_none());
    }

    #[test]
    fn leave_by_counts_buffer_way_there_delay_and_rush_hour() {
        let s = TravelSettings::default(); // flight 120, train 15, way 30, rush +35 %
                                           // Saturday 2026-12-12 14:00 flight: 14:00 - 2 h - 30 min = 11:30.
        let dep = at(2026, 12, 12, 14, 0);
        assert_eq!(leave_by(dep, 0, "flight", 30, &s), at(2026, 12, 12, 11, 30));
        // A 25 minute delay moves it to 11:55; a negative delay is ignored.
        assert_eq!(
            leave_by(dep, 25, "flight", 30, &s),
            at(2026, 12, 12, 11, 55)
        );
        assert_eq!(
            leave_by(dep, -10, "flight", 30, &s),
            at(2026, 12, 12, 11, 30)
        );
        // Train on the same day: 14:00 - 15 min - 30 min = 13:15.
        assert_eq!(leave_by(dep, 0, "train", 30, &s), at(2026, 12, 12, 13, 15));

        // Tuesday 2026-12-08 10:00 train: on the road at 09:15 → no rush hour.
        assert_eq!(
            leave_by(at(2026, 12, 8, 10, 0), 0, "train", 30, &s),
            at(2026, 12, 8, 9, 15)
        );
        // Tuesday 09:00 train: on the road at 08:15 → rush hour, 30 min becomes 41 (40.5 rounded).
        assert_eq!(
            leave_by(at(2026, 12, 8, 9, 0), 0, "train", 30, &s),
            at(2026, 12, 8, 8, 4)
        );
        assert_eq!(traffic_factor(at(2026, 12, 8, 17, 30), 35), 1.35);
        assert_eq!(traffic_factor(at(2026, 12, 12, 17, 30), 35), 1.0);

        let now = at(2026, 12, 12, 10, 5);
        assert_eq!(
            countdown_text(at(2026, 12, 12, 11, 30), now),
            "Leave in 1 h 25 min"
        );
        assert_eq!(
            countdown_text(at(2026, 12, 12, 10, 17), now),
            "Leave in 12 min"
        );
        assert_eq!(countdown_text(at(2026, 12, 12, 10, 5), now), "Leave now");
        assert_eq!(
            countdown_text(at(2026, 12, 12, 9, 57), now),
            "Should have left 8 min ago"
        );
    }

    #[test]
    fn alerts_fire_once_for_heads_up_leave_and_delay() {
        let dir = std::env::temp_dir().join(format!("homepot-travel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut commands = bus.subscribe_commands();
        let svc = TravelService::new_in(bus.clone(), &dir);
        let spoken = |rx: &mut tokio::sync::broadcast::Receiver<Command>| {
            let mut out = Vec::new();
            while let Ok(c) = rx.try_recv() {
                if let Command::Speak(s) = c {
                    out.push(s);
                }
            }
            out
        };

        let dep = at(2030, 6, 15, 14, 0); // a Saturday: leave by 11:30
        let patch = TripPatch {
            kind: Some("flight".into()),
            code: Some("fr1234".into()),
            destination: Some("Madrid".into()),
            depart: Some(dep),
            ..Default::default()
        };
        let trip = svc.add(&patch, "manual", "").unwrap();
        assert_eq!(trip.code, "FR1234");
        assert_eq!(trip.title, "FR1234 to Madrid");
        assert_eq!(trip.leave_by, at(2030, 6, 15, 11, 30));
        assert!(
            svc.add(&TripPatch::default(), "manual", "").is_err(),
            "no departure time, no trip"
        );

        svc.tick_at(at(2030, 6, 15, 9, 0));
        assert!(spoken(&mut commands).is_empty());
        svc.tick_at(at(2030, 6, 15, 11, 18));
        svc.tick_at(at(2030, 6, 15, 11, 19));
        assert_eq!(
            spoken(&mut commands),
            vec!["Leave in 12 minutes for FR1234 to Madrid.".to_owned()]
        );

        // A delay is announced and moves the leave-by time.
        let delayed = svc
            .edit(
                trip.id,
                &TripPatch {
                    delay_min: Some(40),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(delayed.status, "Delayed 40 min");
        assert_eq!(delayed.leave_by, at(2030, 6, 15, 12, 10));
        svc.tick_at(at(2030, 6, 15, 11, 20));
        let said = spoken(&mut commands);
        assert_eq!(said.len(), 1);
        assert!(
            said[0].contains("delayed 40 minutes") && said[0].contains("12:10"),
            "{said:?}"
        );

        svc.tick_at(at(2030, 6, 15, 12, 10));
        svc.tick_at(at(2030, 6, 15, 12, 11));
        let said = spoken(&mut commands);
        assert!(
            said.contains(&"Time to leave for FR1234 to Madrid.".to_owned()),
            "{said:?}"
        );
        assert_eq!(
            said.iter()
                .filter(|s| s.starts_with("Time to leave"))
                .count(),
            1
        );

        // Departed, then gone six hours later.
        svc.tick_at(at(2030, 6, 15, 14, 45));
        assert_eq!(svc.list()[0].status, "Departed");
        svc.tick_at(at(2030, 6, 15, 20, 41));
        assert!(svc.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn calendar_trips_sync_once_and_stay_removed() {
        let dir = std::env::temp_dir().join(format!("homepot-travel-cal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = TravelService::new_in(Bus::new(), &dir);
        let dep = at(2030, 6, 15, 14, 0);
        assert!(svc
            .sync_calendar_event("uid-1", "Flight LH1120 Prague → Frankfurt", "", dep)
            .unwrap());
        assert!(svc
            .sync_calendar_event(
                "uid-1",
                "Flight LH1120 Prague → Frankfurt",
                "Gate A7",
                dep + chrono::Duration::minutes(30)
            )
            .unwrap());
        assert!(!svc
            .sync_calendar_event("uid-2", "Dentist", "", dep)
            .unwrap());
        let trips = svc.list();
        assert_eq!(trips.len(), 1);
        assert_eq!(
            (trips[0].gate.as_str(), trips[0].source.as_str()),
            ("A7", "calendar")
        );
        assert_eq!(trips[0].depart, dep + chrono::Duration::minutes(30));
        assert_eq!(svc.find(None, "lh 1120").map(|t| t.id), Some(trips[0].id));

        assert!(svc.remove(trips[0].id).unwrap());
        assert!(!svc
            .sync_calendar_event("uid-1", "Flight LH1120 Prague → Frankfurt", "", dep)
            .unwrap());
        assert!(svc.list().is_empty());

        let live: Value = serde_json::from_str(r#"{"data":[{"flight_status":"scheduled","departure":{"delay":25,"terminal":"1","gate":"B14"}}]}"#).unwrap();
        let mut trip = svc
            .add(
                &TripPatch {
                    kind: Some("flight".into()),
                    code: Some("FR1".into()),
                    depart: Some(dep),
                    ..Default::default()
                },
                "manual",
                "",
            )
            .unwrap();
        assert!(apply_flight_json(&live, &mut trip));
        assert_eq!(
            (trip.delay_min, trip.gate.as_str(), trip.status.as_str()),
            (25, "B14", "Delayed 25 min")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
