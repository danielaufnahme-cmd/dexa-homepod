//! Tests of `web_school`.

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
    let dir = std::env::temp_dir().join(format!("homepod-webschool-{tag}-{}", std::process::id()));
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
    let js = crate::services::panel_pack::JS;
    let html = crate::services::panel_pack::HTML;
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
fn note_paths_must_be_plain() {
    assert!(plain_note_path("Physics/2026-12-09_ohm.md"));
    assert!(!plain_note_path("../x.md"));
}
