//! Web Control Panel API for school mode, the carry modes, the class recorder and the Study Hub.
//! Chained at the end of the route chain (after `web_tools`).
//!
//! - `GET  /api/school`                     school + carry + lecture views, the battery-saver plan (read only), the trip card
//! - `POST /api/school/mode {on}` · `/api/school/sound {on}`
//! - `POST /api/carry/mode {mode}`          "off" | "school" | "carry"
//! - `POST /api/carry/action {action,value}` one of `CARRY_ACTIONS`
//! - `POST /api/lecture/toggle {subject}` · `/api/lecture/confused` · `/api/lecture/calendar {id,add}`
//! - `GET  /api/study`                      exam bundles, notes, calendar proposals + the Study Hub tiles
//! - `GET  /api/study/note?path=` · `GET /api/study/search?q=`
//! - `GET  /api/study/hub`                  the latest Study Hub screen (the hub answers on the bus; polled by the page)
//! - `POST /api/study/ask {text}` · `/api/study/hub/open {tool,arg}` · `/input {text}` · `/chip {id}` · `/close`
//!
//! Lecture notes and meetings are private: the note, search, hub and ask routes use the Meetings lock area.
//! Everything that comes back (notes, transcripts, model answers) is untrusted text; the page only shows it as text.

use std::sync::{Arc, Mutex, Weak};

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::{Command, Event};
use crate::services::schooltypes::HubScreen;
use crate::services::web_panel::{respond_json, Request};
use crate::services::{carry, lock, ServiceState};

const MAX_TEXT: usize = 2000;
const SEARCH_LIMIT: usize = 20;
type Reply = (&'static str, Value);

/// Carry Mode controls the panel may send.
const CARRY_ACTIONS: [&str; 13] = [
    "pretrip",
    "usb",
    "deep_off",
    "sun_boost",
    "offline_first",
    "screen_off_audio",
    "cinema",
    "hotel_router",
    "captive",
    "monitor",
    "privacy_lock",
    "trip_card",
    "keep_wifi",
];

// ---- the latest Study Hub screen -----------------------------------------------------------------------------------

static LATEST_HUB: Mutex<Option<HubScreen>> = Mutex::new(None);
/// The state the running listener belongs to (a new state, as in tests, gets its own listener).
static LISTENER: Mutex<Option<Weak<ServiceState>>> = Mutex::new(None);

/// Keep the newest `Event::StudyHub` for `GET /api/study/hub`. Called from `services::spawn`, and lazily by the routes.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut current = LISTENER.lock().unwrap();
    if current
        .as_ref()
        .and_then(Weak::upgrade)
        .is_some_and(|s| Arc::ptr_eq(&s, &st))
    {
        return;
    }
    *current = Some(Arc::downgrade(&st));
    let mut events = st.bus.subscribe();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match events.recv().await {
                Ok(Event::StudyHub(screen)) => *LATEST_HUB.lock().unwrap() = Some(screen),
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
}

fn latest_hub() -> HubScreen {
    LATEST_HUB.lock().unwrap().clone().unwrap_or_default()
}

// ---- helpers ---------------------------------------------------------------------------------------------------------

fn bad(msg: &str) -> Reply {
    ("400 Bad Request", json!({"error": msg}))
}

fn done() -> Reply {
    ("200 OK", json!({"ok": true}))
}

fn jv<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

fn plain(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

/// A short plain string field: present, at most `max` characters, no control characters.
fn short<'a>(b: &'a Value, key: &str, max: usize, allow_empty: bool) -> Result<&'a str, Reply> {
    let s = b
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(&format!("Send \"{key}\" as text")))?;
    if (s.is_empty() && !allow_empty) || s.chars().count() > max || !plain(s) {
        return Err(bad(&format!(
            "\"{key}\" must be plain text of 1 to {max} characters"
        )));
    }
    Ok(s)
}

/// Typed or asked text: up to 2000 characters, newlines allowed, never empty.
fn long_text(b: &Value) -> Result<String, Reply> {
    let s = b
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("Send {\"text\": \"...\"}"))?
        .trim();
    if s.is_empty() {
        return Err(bad("The text is empty"));
    }
    if s.chars().count() > MAX_TEXT {
        return Err(bad(&format!(
            "The text is longer than {MAX_TEXT} characters"
        )));
    }
    if s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(bad("The text has control characters"));
    }
    Ok(s.to_owned())
}

fn flag(b: &Value, key: &str) -> Result<bool, Reply> {
    b.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| bad(&format!("Send {{\"{key}\": true}} or false")))
}

/// `Subject/2026-12-09_topic.md`: one folder, one `.md` file, nothing that climbs or hides. (`note_markdown` checks again.)
fn plain_note_path(p: &str) -> bool {
    let parts: Vec<&str> = p.split('/').collect();
    p.chars().count() <= 200
        && parts.len() == 2
        && parts.iter().all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && !s.contains("..")
                && !s.contains(['\\', ':'])
                && plain(s)
        })
        && parts[1].ends_with(".md")
}

fn power_summary(st: &ServiceState) -> Value {
    match st.power_save.plan() {
        None => Value::Null,
        Some(p) => json!({
            "cpu": format!("{:?}", p.cpu), "cores": p.cores, "refresh_hz": p.refresh_hz,
            "brightness": p.brightness.map(|(lo, hi)| json!([lo, hi])),
            "camera": format!("{:?}", p.camera), "wifi": format!("{:?}", p.wifi),
            "usb_power": p.usb_power, "frozen": p.background_frozen,
        }),
    }
}

// ---- routing ---------------------------------------------------------------------------------------------------------

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match handle(req, st) {
        None => Ok(false),
        Some((status, value)) => respond_json(stream, status, &value).await.map(|_| true),
    }
}

fn locked_reply() -> Reply {
    (
        "423 Locked",
        json!({"error": "Locked: use Face ID or your PIN", "area": lock::Area::Meetings.name()}),
    )
}

/// `None` = not one of ours (the chain answers 404).
pub(super) fn handle(req: &Request, st: &Arc<ServiceState>) -> Option<Reply> {
    let path = req.path.as_str();
    let private = matches!(
        path,
        "/api/study" | "/api/study/note" | "/api/study/search" | "/api/study/ask"
    ) || path.starts_with("/api/study/hub");
    let ours = private
        || path.starts_with("/api/school")
        || path.starts_with("/api/carry/")
        || path.starts_with("/api/lecture/");
    if !ours {
        return None;
    }
    if private && !lock::allowed(lock::Area::Meetings) {
        return Some(locked_reply());
    }
    spawn(st.clone(), &st.rt);
    let b = body(req);
    let r = match (req.method.as_str(), path) {
        ("GET", "/api/school") => (
            "200 OK",
            json!({
                "school": jv(&st.school.view()), "carry": jv(&st.carry.view()), "lecture": jv(&st.lectures.view()),
                "power": power_summary(st), "trip": jv(&carry::trip_card(&st.carry.cfg.trip)),
            }),
        ),
        ("POST", "/api/school/mode") => match flag(&b, "on") {
            Ok(on) => send(st, Command::SetSchoolMode(on)),
            Err(e) => e,
        },
        ("POST", "/api/school/sound") => match flag(&b, "on") {
            Ok(on) => send(st, Command::SetAllowSchoolSound(on)),
            Err(e) => e,
        },
        ("POST", "/api/carry/mode") => match b.get("mode").and_then(Value::as_str) {
            Some(m @ ("off" | "school" | "carry")) => send(st, Command::SetCarryMode(m.to_owned())),
            _ => bad("mode must be \"off\", \"school\" or \"carry\""),
        },
        ("POST", "/api/carry/action") => carry_action(st, &b),
        ("POST", "/api/lecture/toggle") => match short(&b, "subject", 80, true) {
            Ok(s) => send(
                st,
                Command::LectureToggle {
                    subject: s.trim().to_owned(),
                },
            ),
            Err(e) => e,
        },
        ("POST", "/api/lecture/confused") => send(st, Command::LectureConfused),
        ("POST", "/api/lecture/calendar") => match (short(&b, "id", 120, false), flag(&b, "add")) {
            (Ok(id), Ok(add)) => send(
                st,
                Command::LectureCalendar {
                    id: id.to_owned(),
                    add,
                },
            ),
            (Err(e), _) | (_, Err(e)) => e,
        },
        ("GET", "/api/study") => (
            "200 OK",
            json!({"overview": jv(&st.lectures.overview()), "tiles": jv(&st.hub.tiles())}),
        ),
        ("GET", "/api/study/note") => {
            let p = req.param("path");
            if !plain_note_path(p) {
                bad("Not a note path")
            } else {
                match st.lectures.note_markdown(p) {
                    Some(md) => ("200 OK", json!({"path": p, "markdown": md})),
                    None => ("404 Not Found", json!({"error": "No such note"})),
                }
            }
        }
        ("GET", "/api/study/search") => {
            let q = req.param("q").trim();
            if q.is_empty() || q.chars().count() > 200 || !plain(q) {
                bad("Add ?q= with 1 to 200 characters")
            } else {
                let hits: Vec<Value> = st
                    .lectures
                    .search(q, SEARCH_LIMIT)
                    .iter()
                    .map(|h| json!({"note": jv(&h.note), "snippet": h.snippet, "score": h.score}))
                    .collect();
                ("200 OK", json!({"hits": hits}))
            }
        }
        ("GET", "/api/study/hub") => ("200 OK", jv(&latest_hub())),
        ("POST", "/api/study/ask") => match long_text(&b) {
            Ok(t) => send(st, Command::AskDexa(t)),
            Err(e) => e,
        },
        ("POST", "/api/study/hub/open") => match (tool_id(&b), short(&b, "arg", 300, true)) {
            (Ok(tool), Ok(arg)) => send(
                st,
                Command::HubOpen {
                    tool,
                    arg: arg.to_owned(),
                },
            ),
            (Err(e), _) | (_, Err(e)) => e,
        },
        ("POST", "/api/study/hub/input") => match long_text(&b) {
            Ok(t) => send(st, Command::HubInput(t)),
            Err(e) => e,
        },
        ("POST", "/api/study/hub/chip") => match short(&b, "id", 64, false) {
            Ok(id) => send(st, Command::HubChip(id.to_owned())),
            Err(e) => e,
        },
        ("POST", "/api/study/hub/close") => send(st, Command::HubClose),
        _ => return None,
    };
    Some(r)
}

fn send(st: &ServiceState, cmd: Command) -> Reply {
    st.bus.send(cmd);
    done()
}

fn tool_id(b: &Value) -> Result<String, Reply> {
    let t = short(b, "tool", 40, false)?;
    if t.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        Ok(t.to_owned())
    } else {
        Err(bad("\"tool\" is a tool id such as \"flashcards\""))
    }
}

fn carry_action(st: &ServiceState, b: &Value) -> Reply {
    let Some(action) = b.get("action").and_then(Value::as_str) else {
        return bad("Send {\"action\": \"usb\", \"value\": \"on\"}");
    };
    if !CARRY_ACTIONS.contains(&action) {
        return bad("Unknown carry action");
    }
    let value = b.get("value").and_then(Value::as_str).unwrap_or("");
    let value_ok = if action == "monitor" {
        matches!(value, "" | "cinema" | "desktop")
    } else {
        matches!(value, "" | "on" | "off")
    };
    if !value_ok {
        return bad("Bad value for this action");
    }
    send(
        st,
        Command::CarryAction {
            action: action.to_owned(),
            value: value.to_owned(),
        },
    )
}

#[cfg(test)]
mod tests;
