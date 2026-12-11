//! Tests of `ntfy`.

use super::*;

fn cfg(server: &str, topic: &str) -> NtfyConfig {
    NtfyConfig {
        server: server.into(),
        topic: topic.into(),
    }
}

#[test]
fn request_is_built_without_sending() {
    let r = build_request(
        &cfg("https://ntfy.example.org/", "dexa-pod"),
        Some(" tk_abc "),
        "Power outage",
        "Wall power lost",
        9,
        &["warning", "zap"],
    )
    .unwrap();
    assert_eq!(r.url, "https://ntfy.example.org");
    assert_eq!(r.bearer.as_deref(), Some("tk_abc"));
    assert_eq!(
        r.body,
        json!({"topic": "dexa-pod", "title": "Power outage", "message": "Wall power lost", "priority": 5, "tags": ["warning", "zap"]})
    );
    assert_eq!(
        build_request(&cfg("https://n.org", "t"), None, "a", "b", 0, &[])
            .unwrap()
            .body["priority"],
        1
    );
    assert!(
        build_request(&cfg("https://n.org", "t"), Some(""), "a", "b", 3, &[])
            .unwrap()
            .bearer
            .is_none()
    );
}

#[test]
fn bad_configuration_is_refused() {
    for (server, topic) in [
        ("", "t"),
        ("https://n.org", ""),
        ("http://n.org", "t"),
        ("ftp://n.org", "t"),
        ("https://n.org", "a/b"),
        ("https://n.org", "a b"),
        ("http://127.0.0.1.evil.org", "t"),
    ] {
        assert!(
            build_request(&cfg(server, topic), None, "a", "b", 3, &[]).is_err(),
            "{server} {topic}"
        );
    }
    assert!(build_request(&cfg("http://127.0.0.1:9", "t"), None, "a", "b", 3, &[]).is_ok());
    assert!(
        build_request(&cfg("http://localhost:9", "t"), None, "a", "   ", 3, &[]).is_err(),
        "empty message"
    );
}

#[test]
fn long_text_is_cut() {
    let r = build_request(
        &cfg("https://n.org", "t"),
        None,
        &"T".repeat(500),
        &"m".repeat(9000),
        3,
        &[],
    )
    .unwrap();
    assert_eq!(r.body["title"].as_str().unwrap().len(), 200);
    assert_eq!(r.body["message"].as_str().unwrap().len(), 4000);
}

#[test]
fn duplicates_wait_and_the_hour_is_capped() {
    let mut d = Dedupe::default();
    assert!(d.allow("a", 300, 1000));
    assert!(!d.allow("a", 300, 1100));
    assert!(d.allow("b", 300, 1100));
    assert!(d.allow("a", 300, 1301), "window over");
    let mut d = Dedupe::default();
    for i in 0..MAX_PER_HOUR {
        assert!(d.allow(&format!("k{i}"), 10, 5000 + i as u64));
    }
    assert!(!d.allow("one-more", 10, 5100), "hourly cap");
    assert!(d.allow("one-more", 10, 5000 + 3601), "cap is per hour");
}

#[test]
fn battery_warns_once_per_discharge() {
    let info = |percent: f32, charging: bool| PowerInfo {
        available: true,
        percent,
        charging,
        ..PowerInfo::default()
    };
    let mut w = BatteryWatch::default();
    assert!(!w.observe(&info(40.0, false)));
    assert!(!w.observe(&info(15.0, false)), "15 is not below 15");
    assert!(w.observe(&info(14.0, false)));
    assert!(!w.observe(&info(13.0, false)), "only once");
    assert!(!w.observe(&info(20.0, false)), "not re-armed yet");
    assert!(!w.observe(&info(12.0, false)));
    w.observe(&info(30.0, false));
    assert!(w.observe(&info(10.0, false)), "re-armed after recovering");
    w.observe(&info(10.0, true));
    assert!(w.observe(&info(9.0, false)), "charging re-arms");
    assert!(
        !BatteryWatch::default().observe(&PowerInfo::default()),
        "no sensor, no warning"
    );
}

#[test]
fn urgent_reminders_are_recognised() {
    assert!(is_urgent_reminder("URGENT: call the bank"));
    assert!(is_urgent_reminder("das ist wichtig"));
    assert!(!is_urgent_reminder("water the plants"));
}

#[tokio::test]
async fn publishes_json_with_bearer_to_a_local_server_and_skips_duplicates() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(Vec::<String>::new()));
    let got2 = got.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).await.unwrap_or(0);
            got2.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .await;
        }
    });
    let n = Ntfy::new(
        cfg(&format!("http://127.0.0.1:{port}"), "dexa"),
        Some("tk_secret".into()),
        tokio::runtime::Handle::current(),
    );
    assert!(n
        .publish("k", 300, "Hello", "World", 4, &["tag"])
        .await
        .unwrap());
    assert!(
        !n.publish("k", 300, "Hello", "World", 4, &["tag"])
            .await
            .unwrap(),
        "duplicate"
    );
    let reqs = got.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].starts_with("POST / HTTP/1.1"));
    assert!(reqs[0]
        .to_lowercase()
        .contains("authorization: bearer tk_secret"));
    assert!(reqs[0].contains("\"topic\":\"dexa\""));
}
