//! Web Control Panel API for school mode, the carry modes, the class recorder and the Study Hub.
//! Chained at the end of the route chain (after `web_tools`).
//!
//! - `GET  /api/school`                     school + carry + lecture views, the battery-saver plan (read only), the trip card
//! - `POST /api/school/mode {on}` · `/api/school/sound {on}`
//! - `POST /api/carry/mode {mode}`          "off" | "school" | "carry"
//! - `POST /api/carry/action {action,value}` the Car Dashboard opens on the device only: `car_dashboard` answers 400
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

/// Carry Mode controls the panel may send. `car_dashboard` and `car_dashboard_close` are NOT here: device button only.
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
    if action.starts_with("car_dashboard") {
        return bad("The Car Dashboard opens from its button on the device only");
    }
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
mod tests {
    use super::*;
    use crate::bus::Bus;
    use crate::config::Config;
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn request(method: &str, target: &str, body: Value) -> Request {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let query: HashMap<String, String> = query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.replace("%2F", "/").replace('+', " ")))
            .collect();
        Request {
            method: method.into(),
            path: path.into(),
            query,
            body: if body.is_null() {
                vec![]
            } else {
                body.to_string().into_bytes()
            },
            headers: HashMap::new(),
        }
    }

    fn state(
        tag: &str,
    ) -> (
        Arc<ServiceState>,
        tokio::sync::broadcast::Receiver<Command>,
        std::path::PathBuf,
    ) {
        let dir =
            std::env::temp_dir().join(format!("homepot-webschool-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bus = Bus::new();
        let cmds = bus.subscribe_commands();
        (
            ServiceState::new_for_test(bus, Arc::new(Config::default()), dir.clone()),
            cmds,
            dir,
        )
    }

    fn status(r: &Option<Reply>) -> &str {
        r.as_ref().map(|r| r.0).unwrap_or("none")
    }

    fn drain(rx: &mut tokio::sync::broadcast::Receiver<Command>) -> Vec<Command> {
        let mut out = Vec::new();
        while let Ok(c) = rx.try_recv() {
            out.push(c);
        }
        out
    }

    #[tokio::test]
    async fn other_routes_are_not_ours() {
        let (st, _rx, dir) = state("other");
        for p in [
            "/api/status",
            "/api/meetings",
            "/api/carry",
            "/api/lectures",
            "/api/studyx",
            "/",
        ] {
            assert!(
                handle(&request("GET", p, Value::Null), &st).is_none(),
                "{p}"
            );
        }
        assert!(handle(&request("GET", "/api/school/nothing", Value::Null), &st).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn school_and_study_views_answer() {
        let (st, _rx, dir) = state("views");
        let r = handle(&request("GET", "/api/school", Value::Null), &st);
        assert_eq!(status(&r), "200 OK");
        let v = r.unwrap().1;
        for k in ["school", "carry", "lecture", "power", "trip"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert!(
            v["school"].get("school_mode").is_some()
                && v["carry"].get("battery_pct").is_some()
                && v["lecture"].get("recording").is_some()
        );
        let r = handle(&request("GET", "/api/study", Value::Null), &st).unwrap();
        assert_eq!(r.0, "200 OK");
        assert!(r.1["overview"]["notes"].is_array() && r.1["tiles"].is_array());
        let r = handle(&request("GET", "/api/study/hub", Value::Null), &st).unwrap();
        assert_eq!((r.0, r.1["blocks"].is_array()), ("200 OK", true));
        let r = handle(
            &request("GET", "/api/study/search?q=ohm+law", Value::Null),
            &st,
        )
        .unwrap();
        assert_eq!((r.0, r.1["hits"].is_array()), ("200 OK", true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn commands_reach_the_bus() {
        let (st, mut rx, dir) = state("bus");
        let post = |p: &str, b: Value| handle(&request("POST", p, b), &st);
        let all = [
            post("/api/school/mode", json!({"on": true})),
            post("/api/school/sound", json!({"on": false})),
            post("/api/carry/mode", json!({"mode": "school"})),
            post("/api/carry/action", json!({"action": "usb", "value": "on"})),
            post(
                "/api/carry/action",
                json!({"action": "monitor", "value": "cinema"}),
            ),
            post("/api/lecture/toggle", json!({"subject": "Physics"})),
            post("/api/lecture/confused", Value::Null),
            post("/api/lecture/calendar", json!({"id": "p1", "add": true})),
            post("/api/study/ask", json!({"text": "What is Ohm's law?"})),
            post(
                "/api/study/hub/open",
                json!({"tool": "flashcards", "arg": "Physics"}),
            ),
            post("/api/study/hub/input", json!({"text": "42"})),
            post("/api/study/hub/chip", json!({"id": "next"})),
            post("/api/study/hub/close", Value::Null),
        ];
        for r in &all {
            assert_eq!(status(r), "200 OK");
        }
        let cmds = drain(&mut rx);
        assert_eq!(cmds.len(), 13);
        assert!(matches!(&cmds[0], Command::SetSchoolMode(true)));
        assert!(matches!(&cmds[1], Command::SetAllowSchoolSound(false)));
        assert!(matches!(&cmds[2], Command::SetCarryMode(m) if m == "school"));
        assert!(
            matches!(&cmds[3], Command::CarryAction { action, value } if action == "usb" && value == "on")
        );
        assert!(
            matches!(&cmds[4], Command::CarryAction { action, value } if action == "monitor" && value == "cinema")
        );
        assert!(matches!(&cmds[5], Command::LectureToggle { subject } if subject == "Physics"));
        assert!(matches!(&cmds[6], Command::LectureConfused));
        assert!(matches!(&cmds[7], Command::LectureCalendar { id, add: true } if id == "p1"));
        assert!(matches!(&cmds[8], Command::AskDexa(t) if t == "What is Ohm's law?"));
        assert!(
            matches!(&cmds[9], Command::HubOpen { tool, arg } if tool == "flashcards" && arg == "Physics")
        );
        assert!(matches!(&cmds[10], Command::HubInput(t) if t == "42"));
        assert!(matches!(&cmds[11], Command::HubChip(c) if c == "next"));
        assert!(matches!(&cmds[12], Command::HubClose));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bad_input_is_refused_and_sends_nothing() {
        let (st, mut rx, dir) = state("bad");
        let post = |p: &str, b: Value| handle(&request("POST", p, b), &st);
        let long = "x".repeat(MAX_TEXT + 1);
        let refused = [
            post("/api/school/mode", json!({"on": "yes"})),
            post("/api/school/mode", Value::Null),
            post("/api/carry/mode", json!({"mode": "sport"})),
            post("/api/carry/mode", json!({})),
            post(
                "/api/carry/action",
                json!({"action": "car_dashboard", "value": "on"}),
            ),
            post(
                "/api/carry/action",
                json!({"action": "car_dashboard_close"}),
            ),
            post("/api/carry/action", json!({"action": "rm_rf"})),
            post(
                "/api/carry/action",
                json!({"action": "usb", "value": "maybe"}),
            ),
            post(
                "/api/carry/action",
                json!({"action": "monitor", "value": "on"}),
            ),
            post("/api/lecture/toggle", json!({"subject": long})),
            post("/api/lecture/toggle", json!({"subject": "a\nb"})),
            post("/api/lecture/calendar", json!({"id": "p1"})),
            post("/api/lecture/calendar", json!({"id": "", "add": true})),
            post("/api/study/ask", json!({"text": long})),
            post("/api/study/ask", json!({"text": "   "})),
            post("/api/study/hub/input", json!({"text": long})),
            post(
                "/api/study/hub/open",
                json!({"tool": "Bad Tool!", "arg": ""}),
            ),
            post(
                "/api/study/hub/open",
                json!({"tool": "flashcards", "arg": 5}),
            ),
            post("/api/study/hub/chip", json!({"id": 3})),
        ];
        for (i, r) in refused.iter().enumerate() {
            assert_eq!(status(r), "400 Bad Request", "case {i}");
        }
        assert!(drain(&mut rx).is_empty());
        let max_ok = handle(
            &request(
                "POST",
                "/api/study/ask",
                json!({"text": "x".repeat(MAX_TEXT)}),
            ),
            &st,
        );
        assert_eq!(status(&max_ok), "200 OK");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn notes_are_read_only_by_safe_path() {
        let (st, _rx, dir) = state("notes");
        std::fs::create_dir_all(dir.join("Study/Physics")).unwrap();
        std::fs::write(
            dir.join("Study/Physics/2026-12-09_ohm.md"),
            "# Ohm\n<b>x</b>",
        )
        .unwrap();
        std::fs::write(dir.join("secret.md"), "no").unwrap();
        let get = |p: &str| {
            handle(
                &request("GET", &format!("/api/study/note?path={p}"), Value::Null),
                &st,
            )
            .unwrap()
        };
        let ok = get("Physics%2F2026-12-09_ohm.md");
        assert_eq!(ok.0, "200 OK");
        assert_eq!(ok.1["markdown"], "# Ohm\n<b>x</b>");
        assert_eq!(get("Physics%2Fmissing.md").0, "404 Not Found");
        for bad in [
            "..%2Fsecret.md",
            "Physics%2F..%2F..%2Fsecret.md",
            "%2Fetc%2Fpasswd",
            "secret.md",
            "Physics%2F.hidden.md",
            "Physics%2Fa.txt",
            "",
            "A%2FB%2Fc.md",
            "Physics%5C..%5Cx.md",
        ] {
            assert_eq!(get(bad).0, "400 Bad Request", "{bad}");
        }
        assert_eq!(
            handle(&request("GET", "/api/study/search?q=", Value::Null), &st)
                .unwrap()
                .0,
            "400 Bad Request"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_hub_screen_is_kept_from_the_bus() {
        let (st, _rx, dir) = state("hub");
        // The first call starts the listener; the screen the hub emits afterwards is what the page sees.
        let _ = handle(&request("GET", "/api/study/hub", Value::Null), &st);
        let screen = HubScreen {
            open: true,
            title: "Ask Dexa <i>".into(),
            ..Default::default()
        };
        let mut seen = false;
        for _ in 0..50 {
            st.bus.emit(Event::StudyHub(screen.clone()));
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let r = handle(&request("GET", "/api/study/hub", Value::Null), &st).unwrap();
            if r.1["title"] == "Ask Dexa <i>" {
                seen = r.1["open"] == true;
                break;
            }
        }
        assert!(seen);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn route_writes_a_json_answer_to_the_socket() {
        let (st, _rx, dir) = state("socket");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let mut c = TcpStream::connect(addr).await.unwrap();
            let mut out = Vec::new();
            c.write_all(b"x").await.unwrap();
            let _ = c.read_to_end(&mut out).await;
            String::from_utf8_lossy(&out).into_owned()
        });
        let (mut server, _) = listener.accept().await.unwrap();
        assert!(route(
            &request("POST", "/api/carry/mode", json!({"mode": "bogus"})),
            &mut server,
            &st
        )
        .await
        .unwrap());
        assert!(!route(
            &request("GET", "/api/status", Value::Null),
            &mut server,
            &st
        )
        .await
        .unwrap());
        drop(server);
        let text = client.await.unwrap();
        assert!(text.starts_with("HTTP/1.1 400"), "{text}");
        assert!(text.contains("mode must be"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_calls_only_routes_that_exist_and_escapes_text() {
        let js = include_str!("panel_pack.js");
        let html = include_str!("panel_pack.html");
        for route in [
            "/api/school'",
            "/api/school/mode",
            "/api/school/sound",
            "/api/carry/mode",
            "/api/carry/action",
            "/api/lecture/toggle",
            "/api/lecture/confused",
            "/api/lecture/calendar",
            "/api/study'",
            "/api/study/note?path=",
            "/api/study/search?q=",
            "/api/study/hub'",
            "/api/study/ask",
            "/api/study/hub/open",
            "/api/study/hub/input",
            "/api/study/hub/chip",
            "/api/study/hub/close",
        ] {
            assert!(js.contains(route), "panel_pack.js never calls {route}");
        }
        assert!(
            html.contains("id=\"tab-school\"")
                && js.contains("['school', 'School'")
                && js.contains("LOADERS.school")
        );
        assert!(
            !js.contains("car_dashboard"),
            "the Car Dashboard must not be reachable from the page"
        );
        // Every id the School script reads exists in the page.
        let start = js.find("// ---- School").expect("School section");
        let mut missing = Vec::new();
        for part in js[start..].split("$('").skip(1) {
            let id = part.split('\'').next().unwrap();
            if !html.contains(&format!("id=\"{id}\"")) {
                missing.push(id.to_owned());
            }
        }
        assert!(
            missing.is_empty(),
            "ids missing in panel_pack.html: {missing:?}"
        );
        // Untrusted text never goes through innerHTML.
        assert!(!js[start..].contains("innerHTML") && !js[start..].contains("insertAdjacentHTML"));
    }

    #[test]
    fn carry_actions_never_include_the_car_dashboard() {
        assert!(CARRY_ACTIONS
            .iter()
            .all(|a| !a.starts_with("car_dashboard")));
        assert!(plain_note_path("Physics/2026-12-09_ohm.md"));
        assert!(!plain_note_path("../x.md"));
    }
}
