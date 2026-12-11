//! Unit tests for the engine: drop classification and message handling against a mock HomePod.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use dexa_link::{DropKind, ToPc, MAX_TEXT_BYTES};
use tokio::sync::watch;

use super::commands::{classify_drop, truncate_text};
use super::handler::handle_message;
use super::shared::Shared;
use super::ui::LinkState;
use crate::config::Config;
use crate::transport::{self, LinkKind};

#[test]
fn drop_classification() {
    let no = |_: &str| false;
    assert_eq!(
        classify_drop(" https://a.b/c ", no),
        (DropKind::Link, "https://a.b/c".into())
    );
    assert_eq!(classify_drop("https://a.b hello", no).0, DropKind::Text);
    assert_eq!(
        classify_drop("/home/x/f.pdf", |_| true),
        (DropKind::File, "/home/x/f.pdf".into())
    );
    assert_eq!(classify_drop("/home/x/missing", no).0, DropKind::Text);
    assert_eq!(
        classify_drop("file:///home/x/f.pdf", no),
        (DropKind::File, "/home/x/f.pdf".into())
    );
    assert_eq!(
        classify_drop("note to self", no),
        (DropKind::Text, "note to self".into())
    );
}

#[test]
fn text_is_truncated_on_a_char_boundary() {
    let s = "ä".repeat(MAX_TEXT_BYTES);
    let t = truncate_text(&s);
    assert!(t.len() <= MAX_TEXT_BYTES && t.chars().all(|c| c == 'ä'));
}

fn shared_for_test(cfg: Config) -> (Shared, Arc<std::sync::Mutex<Vec<String>>>) {
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let e2 = events.clone();
    let (state, _) = watch::channel(LinkState::default());
    let shared = Shared {
        cfg: RwLock::new(Arc::new(cfg)),
        config_path: PathBuf::from("/nonexistent/never-written.toml"),
        http: transport::short_client(),
        stream_http: transport::stream_client(),
        state,
        ui: Arc::new(move |e| e2.lock().unwrap().push(format!("{e:?}"))),
        night: Default::default(),
    };
    (shared, events)
}

#[tokio::test]
async fn unknown_macro_and_disabled_restart_are_answered_not_run() {
    let (base, seen) = transport::testutil::homepod("tok").await;
    let (shared, _events) = shared_for_test(Config::default());
    shared.state.send_replace(LinkState {
        kind: Some(LinkKind::Lan),
        base,
        status: None,
        error: None,
    });
    *shared.cfg.write().unwrap() = Arc::new(Config {
        token: crate::config::Secret::new("tok"),
        ..Config::default()
    });
    handle_message(
        &shared,
        ToPc::Macro {
            id: "format_disk; reboot".into(),
        },
    )
    .await;
    handle_message(&shared, ToPc::Restart).await;
    let bodies: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(_, b)| b.clone())
        .collect();
    assert!(
        bodies[0].contains(r#""type":"macro_result""#)
            && bodies[0].contains(r#""ok":false"#)
            && bodies[0].contains("unknown macro")
    );
    assert!(bodies[1].contains(r#""type":"restart_result""#) && bodies[1].contains("disabled"));
    assert_eq!(bodies.len(), 2);
}

#[tokio::test]
async fn screenshot_switch_off_refuses_without_running_anything() {
    let (base, seen) = transport::testutil::homepod("tok").await;
    let mut cfg = Config {
        token: crate::config::Secret::new("tok"),
        ..Config::default()
    };
    cfg.screenshot.enabled = false;
    let (shared, _) = shared_for_test(cfg);
    shared.state.send_replace(LinkState {
        kind: Some(LinkKind::Usb),
        base,
        status: None,
        error: None,
    });
    handle_message(&shared, ToPc::Screenshot { request_id: 8 }).await;
    let body = seen.lock().unwrap().last().unwrap().1.clone();
    assert!(
        body.contains(r#""request_id":8"#)
            && body.contains(r#""ok":false"#)
            && body.contains("disabled")
    );
}
