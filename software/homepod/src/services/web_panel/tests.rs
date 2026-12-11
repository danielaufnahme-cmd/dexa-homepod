//! Tests of the web panel: display-mode parsing, wallpaper presets and the access gate before the routes.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::settings::parse_display_mode;
use super::wallpapers::*;
use super::*;
use crate::bus::DisplayMode;

#[test]
fn display_mode_is_never_guessed() {
    assert_eq!(
        parse_display_mode("TouchWake"),
        Some(DisplayMode::TouchWake)
    );
    assert_eq!(parse_display_mode("AlwaysOn"), Some(DisplayMode::AlwaysOn));
    assert_eq!(parse_display_mode("Off"), Some(DisplayMode::Off));
    for bad in [
        "",
        "off",
        "Off (Screen Black)",
        "undefined",
        "TouchWake (Recommended)",
    ] {
        assert_eq!(parse_display_mode(bad), None, "{bad:?}");
    }
}

#[test]
fn wallpaper_names_cannot_leave_the_folder() {
    let dir = std::env::temp_dir().join(format!("homepod-wp-{}", std::process::id()));
    let thumbs = dir.join("thumbs");
    std::fs::create_dir_all(&thumbs).unwrap();
    std::fs::write(dir.join("forest.jpg"), b"one").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();

    let src = wallpaper_source_from(Some(dir.clone()), None);
    assert_eq!(src.files, vec!["forest.jpg".to_string()]);
    assert!(src.thumbs.is_some());
    assert!(wallpaper_file(&src, "forest.jpg").is_some());
    for bad in [
        "../forest.jpg",
        "thumbs/forest.jpg",
        "/etc/passwd",
        "..",
        "notes.txt",
        "",
        ".hidden.jpg",
    ] {
        assert!(wallpaper_file(&src, bad).is_none(), "{bad:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fallback_folder_is_deduplicated() {
    let dir = std::env::temp_dir().join(format!("homepod-wp-fallback-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.jpg"), b"same bytes").unwrap();
    std::fs::write(dir.join("a.png"), b"other bytes").unwrap(); // same name, other type
    std::fs::write(dir.join("b.jpg"), b"same bytes").unwrap(); // same content
    std::fs::write(dir.join("c.jpg"), b"unique").unwrap();

    let src = wallpaper_source_from(None, Some(dir.clone()));
    assert_eq!(src.files, vec!["a.jpg".to_string(), "c.jpg".to_string()]);
    assert!(src.thumbs.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the real request path with an injected peer address (the tests themselves connect from loopback)

/// Send `raw` to `handle_conn` as if it came from `peer`; returns the full answer text.
async fn ask_as(
    st: &Arc<ServiceState>,
    access: &Arc<access::Access>,
    peer: &str,
    raw: &str,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let raw = raw.to_owned();
    let client = tokio::spawn(async move {
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(raw.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = c.read_to_end(&mut out).await;
        String::from_utf8_lossy(&out).into_owned()
    });
    let (server, _) = listener.accept().await.unwrap();
    let _ = handle_conn(
        server,
        peer.parse().unwrap(),
        Bus::new(),
        st.clone(),
        access.clone(),
    )
    .await;
    client.await.unwrap()
}

fn get(path: &str, extra_headers: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: homepod\r\n{extra_headers}\r\n")
}

fn test_state(tag: &str) -> (Arc<ServiceState>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("homepod-webaccess-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    (
        ServiceState::new_for_test(
            Bus::new(),
            Arc::new(crate::config::Config::default()),
            dir.clone(),
        ),
        dir,
    )
}

#[tokio::test]
async fn only_loopback_tailscale_and_listed_networks_reach_the_panel() {
    let (st, dir) = test_state("peers");
    let access = Arc::new(access::for_test(&["192.168.1.0/24"]));
    let ok_page = get("/api/settings", "");
    for peer in [
        "127.0.0.1",
        "::1",
        "100.64.0.1",
        "100.127.255.255",
        "::ffff:100.64.0.1",
        "fd7a:115c:a1e0::7",
        "192.168.1.20",
        "::ffff:192.168.1.20",
    ] {
        let text = ask_as(&st, &access, peer, &ok_page).await;
        assert!(text.starts_with("HTTP/1.1 200"), "{peer}: {text}");
    }
    for peer in [
        "100.63.255.255",
        "100.128.0.0",
        "8.8.8.8",
        "192.168.2.20",
        "::ffff:8.8.8.8",
        "2001:db8::1",
        "fe80::1",
    ] {
        let text = ask_as(&st, &access, peer, &ok_page).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{peer}: {text}");
        assert!(text.contains("Tailscale"), "{text}");
        assert!(
            !text.contains("use_24h"),
            "a refused request must not leak data: {text}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn headers_cannot_change_the_address() {
    let (st, dir) = test_state("headers");
    let access = Arc::new(access::for_test(&[]));
    let spoof = get("/api/settings", "X-Forwarded-For: 100.64.0.1\r\nForwarded: for=127.0.0.1\r\nX-Real-IP: 127.0.0.1\r\nHost: 127.0.0.1\r\n");
    let text = ask_as(&st, &access, "8.8.8.8", &spoof).await;
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_check_runs_before_the_lock_and_the_routes() {
    let (st, dir) = test_state("order");
    let access = Arc::new(access::for_test(&[]));
    // A privacy-locked path, a write route, a media route and an unknown path: all 403 from outside, none 404/423/400.
    for raw in [
        get("/api/faces", ""),
        get("/api/camera/snapshot", ""),
        get("/nonexistent", ""),
        "POST /api/settings HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}".to_owned(),
        "POST /api/update/request HTTP/1.1\r\nContent-Length: 0\r\n\r\n".to_owned(),
    ] {
        let text = ask_as(&st, &access, "203.0.113.9", &raw).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{raw}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn link_paths_need_the_valid_token_from_outside() {
    let (st, dir) = test_state("link");
    let access = Arc::new(access::for_test(&[]));
    // No hub / no valid token: refused by the address check (403), exactly like any other path.
    for raw in [
        get("/api/status", "X-Dexa-Token: wrong\r\n"),
        get("/api/link/stream", "X-Dexa-Token: wrong\r\n"),
        get("/api/status", ""),
    ] {
        let text = ask_as(&st, &access, "203.0.113.9", &raw).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{raw}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_wifi_setup_portal_is_open_to_hotspot_clients_only_while_it_runs() {
    let (st, dir) = test_state("setup");
    let access = Arc::new(access::for_test(&[]));
    // Hotspot down: nothing is open to the hotspot subnet.
    let text = ask_as(&st, &access, "192.168.4.12", &get("/setup", "")).await;
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");

    st.net.set_active_for_test(true);
    let text = ask_as(&st, &access, "192.168.4.12", &get("/setup", "")).await;
    assert!(
        text.starts_with("HTTP/1.1 200") && text.contains("Wi-Fi setup"),
        "{text}"
    );
    let text = ask_as(&st, &access, "192.168.4.12", &get("/api/wifi/scan", "")).await;
    assert!(
        text.starts_with("HTTP/1.1 200") && text.contains("networks"),
        "{text}"
    );
    let text = ask_as(&st, &access, "192.168.4.12", &get("/generate_204", "")).await;
    assert!(
        text.starts_with("HTTP/1.1 302") && text.contains("Location: /setup"),
        "{text}"
    );
    let connect = "POST /api/wifi/connect HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}";
    let text = ask_as(&st, &access, "192.168.4.12", connect).await;
    assert!(
        text.starts_with("HTTP/1.1 400"),
        "reaches the route, which refuses the empty body: {text}"
    );
    // Everything else stays closed to the same client, and the setup pages stay closed to other networks.
    for p in [
        "/api/settings",
        "/api/faces",
        "/api/camera/snapshot",
        "/api/status",
        "/fonts/PublicSans.ttf",
    ] {
        let text = ask_as(&st, &access, "192.168.4.12", &get(p, "")).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{p}: {text}");
    }
    let text = ask_as(
        &st,
        &access,
        "192.168.4.12",
        "POST /api/update/request HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");
    let text = ask_as(&st, &access, "192.168.1.12", &get("/setup", "")).await;
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
