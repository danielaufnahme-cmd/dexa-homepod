//! Tests of `watchdog`.

use std::time::Duration;

use super::checks::{check_http, check_tcp};
use super::service::Watchdog;
use super::*;
use crate::bus::{Bus, Event};
use base64::Engine;

const CERT_UTC: &str = "MIIBVjCB/KADAgECAhQfFDekhLM3jBA/972toPa4UaG6WjAKBggqhkjOPQQDAjARMQ8wDQYDVQQDDAZhLnRlc3QwHhcNMjYxMjA5MDgxMDU1WhcNMzYxMjA2MDgxMDU1WjARMQ8wDQYDVQQDDAZhLnRlc3QwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAASnF9N2pGLAr8M1M1sf5zbLo7Qr5QBB4KOmeqDLTxu1jfT611JG1jWSypVijd+wKkRJn8IsGD3C2ga4IrZyn8SWozIwMDAdBgNVHQ4EFgQU0Dr2ScidvOIQUsEGncW5IwQCbYcwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEA9dA/pxBJUvGZoGPInWi/d9G+7XyPSWIiXrZ1xn/9+ksCIQCujS2chR4/Axw4t3e1H2737blVbUFVwSo0RiO3BOhqVg==";
const CERT_GENERALIZED: &str = "MIIBVzCB/qADAgECAhRBzBs2fjuZFLHcZIbBAuWcbhmpmzAKBggqhkjOPQQDAjARMQ8wDQYDVQQDDAZiLnRlc3QwIBcNMjYxMjA5MDgxMDU1WhgPMjA1OTEwMTcwODEwNTVaMBExDzANBgNVBAMMBmIudGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABAwdxSZ8Z5Jfs5ouLRUvMAwkEDTkQMkuB+R9LuGaD+zztqehyWsHzxIXeErRNIyzDJXxHaO1V+DRaw/gGHbxJxGjMjAwMB0GA1UdDgQWBBS6NozEhZEqHKo6t3UaUMoWKY5f4zAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIB03M/gYXJFyAva65Br573Nprd1HQn8LkiMFAWZOFfbnAiEAvamHfvUkh+iPwgiChxEgaEXYEMBNeE2TNhK01Ya7Eaw=";

fn der(b64: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

#[test]
fn down_needs_consecutive_failures_and_recovery_reports_downtime() {
    let mut t = Tracker::default();
    assert_eq!(t.observe(false, 100, 2), Transition::None);
    assert!(t.is_up() && t.failing());
    assert_eq!(
        t.observe(true, 160, 2),
        Transition::None,
        "one blip is forgotten"
    );
    assert!(!t.failing());
    assert_eq!(t.observe(false, 200, 2), Transition::None);
    assert_eq!(t.observe(false, 260, 2), Transition::WentDown);
    assert!(!t.is_up());
    assert_eq!(
        t.observe(false, 320, 2),
        Transition::None,
        "no repeat alert while down"
    );
    assert_eq!(t.down_since(), Some(200));
    assert_eq!(
        t.observe(true, 500, 2),
        Transition::Recovered { downtime_s: 300 }
    );
    assert!(t.is_up());
    assert_eq!(t.observe(true, 560, 2), Transition::None);
    let mut one = Tracker::default();
    assert_eq!(one.observe(false, 1, 1), Transition::WentDown);
    assert_eq!(
        Tracker::default().observe(false, 1, 0),
        Transition::WentDown,
        "0 behaves like 1"
    );
}

#[test]
fn downtime_text_and_expiry_maths() {
    assert_eq!(fmt_downtime(45), "45 s");
    assert_eq!(fmt_downtime(300), "5 min");
    assert_eq!(fmt_downtime(3 * 3600 + 120), "3 h 2 min");
    assert_eq!(fmt_downtime(2 * 86_400 + 5 * 3600), "2 d 5 h");
    assert_eq!(days_until(86_400 * 10 + 5, 0), 10);
    assert_eq!(days_until(86_400 * 10 - 1, 0), 9);
    assert_eq!(days_until(0, 3600), -1, "expired an hour ago");
    let mut warned = false;
    assert!(!cert_warning(30, &mut warned));
    assert!(!cert_warning(14, &mut warned), "14 days is still fine");
    assert!(cert_warning(13, &mut warned));
    assert!(!cert_warning(12, &mut warned), "once");
    assert!(!cert_warning(60, &mut warned));
    assert!(cert_warning(5, &mut warned), "re-armed after renewal");
}

#[test]
fn certificate_end_date_is_read_from_der() {
    assert_eq!(cert_not_after(&der(CERT_UTC)), Some(2_112_163_855));
    assert_eq!(cert_not_after(&der(CERT_GENERALIZED)), Some(2_833_603_855));
    assert_eq!(cert_not_after(b"garbage"), None);
    assert_eq!(cert_not_after(&[]), None);
    let mut cut = der(CERT_UTC);
    cut.truncate(100);
    assert_eq!(cert_not_after(&cut), None);
}

#[test]
fn server_entries_are_validated() {
    let ok = |kind: &str, target: &str| validate_server(&server("x", kind, target, true)).is_ok();
    assert!(ok("http", "https://cloud.example.com") && ok("http", "http://10.0.0.5:8080/health"));
    assert!(!ok("http", "ftp://x.org") && !ok("http", "cloud.example.com") && !ok("http", ""));
    assert!(ok("tcp", "192.168.1.10:22") && ok("tcp", "[::1]:22"));
    assert!(!ok("tcp", "192.168.1.10") && !ok("tcp", "host:99999") && !ok("tcp", "-bad:22"));
    assert!(ok("tls", "cloud.example.com") && ok("tls", "cloud.example.com:8443"));
    assert!(ok("ping", "1.1.1.1") && ok("ping", "gateway") && ok("ping", "example.org"));
    assert!(
        !ok("ping", "-f")
            && !ok("ping", "1.1.1.1; reboot")
            && !ok("ping", "a b")
            && !ok("ping", "")
    );
    assert!(!ok("icmp", "1.1.1.1"));
    assert!(validate_server(&server("", "ping", "1.1.1.1", true)).is_err());
    assert!(default_servers().iter().all(|s| validate_server(s).is_ok()));
    let names: Vec<_> = default_servers().into_iter().map(|s| s.name).collect();
    assert_eq!(
        names,
        ["Internet", "Gateway"],
        "only generic checks, no personal server by default"
    );
    assert!(default_servers()
        .iter()
        .all(|s| s.target == "1.1.1.1" || s.target == "gateway"));
}

fn dog(name: &str) -> (Watchdog, Bus, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("homepod-dog-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    (
        Watchdog::new(bus.clone(), &dir, WatchdogConfig::default()),
        bus,
        dir,
    )
}

fn res(ok: bool) -> CheckResult {
    CheckResult {
        ok,
        detail: "x".into(),
        ms: 1,
        cert_days: None,
    }
}

#[test]
fn down_and_recovery_are_announced_once_each() {
    let (d, bus, dir) = dog("announce");
    let mut rx = bus.subscribe();
    assert_eq!(d.apply("Mail", res(false), 1000), Transition::None);
    assert!(rx.try_recv().is_err(), "first failure is silent");
    assert_eq!(d.apply("Mail", res(false), 1060), Transition::WentDown);
    match rx.try_recv().unwrap() {
        Event::Notification { kind, title, .. } => assert_eq!(
            (kind.as_str(), title.as_str()),
            ("watchdog", "Mail is DOWN")
        ),
        e => panic!("{e:?}"),
    }
    assert!(matches!(rx.try_recv().unwrap(), Event::Toast(_)));
    assert_eq!(d.apply("Mail", res(false), 1120), Transition::None);
    assert!(rx.try_recv().is_err());
    assert_eq!(
        d.apply("Mail", res(true), 1300),
        Transition::Recovered { downtime_s: 300 }
    );
    match rx.try_recv().unwrap() {
        Event::Notification { text, .. } => assert!(text.contains("5 min"), "{text}"),
        e => panic!("{e:?}"),
    }
    assert_eq!(
        d.snapshot()["servers"].as_array().unwrap().len(),
        default_servers().len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn certificate_warning_is_announced_once() {
    let (d, bus, dir) = dog("cert");
    let mut rx = bus.subscribe();
    let r = |days| CheckResult {
        ok: true,
        detail: String::new(),
        ms: 1,
        cert_days: Some(days),
    };
    d.apply("TLS", r(40), 1);
    assert!(rx.try_recv().is_err());
    d.apply("TLS", r(10), 2);
    assert!(
        matches!(rx.try_recv().unwrap(), Event::Notification { text, .. } if text.contains("expires in 10 days"))
    );
    let _ = rx.try_recv();
    d.apply("TLS", r(9), 3);
    assert!(rx.try_recv().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edits_are_checked_saved_and_reloaded() {
    let (d, _, dir) = dog("edit");
    assert!(d
        .set_servers(vec![server("a", "ping", "-f", true)], None, None)
        .is_err());
    assert!(
        d.set_servers(
            vec![
                server("a", "ping", "127.0.0.1", true),
                server("a", "tcp", "127.0.0.1:1", true)
            ],
            None,
            None
        )
        .is_err(),
        "same name twice"
    );
    d.set_servers(
        vec![server(" local ", "tcp", "127.0.0.1:22", true)],
        Some(5),
        Some(3),
    )
    .unwrap();
    let again = Watchdog::new(Bus::new(), &dir, WatchdogConfig::default());
    let c = again.cfg.lock().unwrap().clone();
    assert_eq!(
        c.servers,
        vec![server("local", "tcp", "127.0.0.1:22", true)]
    );
    assert_eq!((c.interval_secs, c.failures_to_down), (MIN_INTERVAL_S, 3));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn tcp_and_http_checks_against_local_servers() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let mut b = [0u8; 1024];
            let n = s.read(&mut b).await.unwrap_or(0);
            let code = if String::from_utf8_lossy(&b[..n]).contains("GET /boom") {
                "503 Service Unavailable"
            } else {
                "404 Not Found"
            };
            let _ = s
                .write_all(
                    format!("HTTP/1.1 {code}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                )
                .await;
        }
    });
    let t = Duration::from_secs(3);
    assert!(check_tcp(&format!("127.0.0.1:{port}"), t).await.ok);
    assert!(!check_tcp("127.0.0.1:1", t).await.ok);
    let r = check_http(&format!("http://127.0.0.1:{port}/missing"), t).await;
    assert!(r.ok, "404 is below 500: {}", r.detail);
    let r = check_http(&format!("http://127.0.0.1:{port}/boom"), t).await;
    assert!(!r.ok && r.detail == "HTTP 503");
    assert!(!check_http("http://127.0.0.1:1/", t).await.ok);
}
