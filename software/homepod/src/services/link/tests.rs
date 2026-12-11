//! Tests of `link`.

use super::*;
use crate::bus::{Bus, Command, Event};
use dexa_link::{decode_line, DropKind, ToHomepod, ToPc};
use dexa_link::{ClipEntry, RepoSync};
use std::path::PathBuf;

fn hub_in(name: &str, token: Option<&str>) -> (LinkHub, PathBuf) {
    let dir = std::env::temp_dir().join(format!("homepod-link-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    (
        LinkHub::new(Bus::new(), &dir, token.map(str::to_owned)),
        dir,
    )
}

#[test]
fn token_check_is_strict() {
    assert!(token_ok(Some("s3cret"), Some("s3cret")));
    assert!(token_ok(Some("s3cret"), Some(" s3cret ")));
    assert!(!token_ok(Some("s3cret"), Some("s3cres")));
    assert!(!token_ok(Some("s3cret"), Some("s3cret2")));
    assert!(!token_ok(Some("s3cret"), None));
    assert!(!token_ok(None, Some("anything")));
    assert!(!token_ok(Some(""), Some("")));
    assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"abc", b"ab"));
}

#[test]
fn no_token_means_link_off() {
    let (h, _) = hub_in("off", None);
    assert!(!h.enabled());
    assert!(!h.authorized(Some("x")));
    assert!(h.send(ToPc::Ping).unwrap_err().contains("off"));
}

#[test]
fn telemetry_and_job_frames_become_events() {
    let (h, _) = hub_in("tel", Some("t"));
    let mut rx = h.bus.subscribe();
    h.handle_frame(ToHomepod::Telemetry {
        cpu_temp_c: Some(55.5),
        gpu_temp_c: None,
        ram_used_mb: 1000,
        ram_total_mb: 16000,
        load: [1.5, 1.0, 0.5],
        vram_used_mb: 2048,
        vram_total_mb: 8192,
    });
    assert_eq!(
        rx.try_recv().unwrap(),
        Event::PcTelemetry {
            cpu_temp_c: Some(55.5),
            gpu_temp_c: None,
            ram_used_mb: 1000,
            ram_total_mb: 16000,
            vram_used_mb: 2048,
            vram_total_mb: 8192,
            online: true
        }
    );
    assert_eq!(h.telemetry().unwrap().ram_total_mb, 16000);
    h.handle_frame(ToHomepod::JobDone {
        command: "make".into(),
        exit_code: 2,
        duration_ms: 125_000,
    });
    assert!(matches!(
        rx.try_recv().unwrap(),
        Event::PcJobDone { exit_code: 2, .. }
    ));
    match rx.try_recv().unwrap() {
        Event::Notification { text, .. } => assert!(
            text.contains("failed (exit 2)") && text.contains("2m 5s"),
            "{text}"
        ),
        e => panic!("{e:?}"),
    }
    assert!(matches!(rx.try_recv().unwrap(), Event::Toast(_)));
}

#[test]
fn drops_are_kept_to_twenty_and_survive_restart() {
    let (h, dir) = hub_in("drop", Some("t"));
    for i in 0..25 {
        h.handle_frame(ToHomepod::Drop {
            kind: DropKind::Link,
            content: format!("https://x/{i}"),
        });
    }
    assert_eq!(h.drops().len(), 20);
    assert_eq!(h.drops()[0].content, "https://x/24");
    let again = LinkHub::new(Bus::new(), &dir, Some("t".into()));
    assert_eq!(again.drops().len(), 20);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clipboard_is_capped_and_filtered() {
    let (h, _) = hub_in("clip", Some("t"));
    let mut entries: Vec<ClipEntry> = (0..30)
        .map(|i| ClipEntry {
            text: format!("e{i}"),
        })
        .collect();
    entries.insert(0, ClipEntry { text: "   ".into() });
    h.handle_frame(ToHomepod::Clipboard { entries });
    let c = h.clipboard();
    assert_eq!(c.len(), 20);
    assert_eq!(c[0], "e0");
}

#[test]
fn screenshot_must_have_been_asked_for_and_be_a_png() {
    let (h, dir) = hub_in("shot", Some("t"));
    let (_, mut stream_rx) = h.open_stream(None);
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let b64 = dexa_link::encode_png(&png).unwrap();
    // Unsolicited: dropped.
    h.handle_frame(ToHomepod::ScreenshotReply {
        request_id: 999,
        ok: true,
        png_base64: Some(b64.clone()),
        error: None,
    });
    assert!(!dir.join("pc_screens").exists());
    // Asked for: saved.
    let id = h.request_screenshot().unwrap();
    assert_eq!(
        stream_rx.try_recv().unwrap(),
        ToPc::Screenshot { request_id: id }
    );
    h.handle_frame(ToHomepod::ScreenshotReply {
        request_id: id,
        ok: true,
        png_base64: Some(b64),
        error: None,
    });
    let saved = std::fs::read_dir(dir.join("pc_screens")).unwrap().count();
    assert_eq!(saved, 1);
    // Not a picture: refused even when asked for.
    let id2 = h.request_screenshot().unwrap();
    h.handle_frame(ToHomepod::ScreenshotReply {
        request_id: id2,
        ok: true,
        png_base64: Some(dexa_link::encode_png(b"<html>").unwrap()),
        error: None,
    });
    assert_eq!(
        std::fs::read_dir(dir.join("pc_screens")).unwrap().count(),
        1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outgoing_frames_need_a_connected_pc_and_valid_input() {
    let (h, _) = hub_in("out", Some("t"));
    assert_eq!(h.send_chat("hi").unwrap_err(), "PC is not connected");
    let (id, mut rx) = h.open_stream(Some("10.55.0.2".parse().unwrap()));
    assert!(h.peer_on_usb());
    h.send_macro("lock-screen").unwrap();
    assert!(h.send_macro("rm -rf /").is_err());
    assert!(h.send_macro("").is_err());
    assert!(h.send_brightness("DP-1", 101).is_err());
    h.send_brightness("DP-1", 40).unwrap();
    h.send_night_light(true, None).unwrap();
    assert!(h.send_chat("   ").is_err());
    assert_eq!(
        rx.try_recv().unwrap(),
        ToPc::Macro {
            id: "lock-screen".into()
        }
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        ToPc::Brightness {
            output: "DP-1".into(),
            percent: 40
        }
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        ToPc::NightLight {
            on: true,
            temperature: 4500
        }
    );
    // A new stream replaces the old one; closing the old id leaves the new one alone.
    let (id2, _rx2) = h.open_stream(None);
    h.close_stream(id);
    assert!(h.connected());
    h.close_stream(id2);
    assert!(!h.connected());
}

#[test]
fn mic_frames_become_commands_once_per_change() {
    let (h, _) = hub_in("mic", Some("t"));
    let mut rx = h.bus.subscribe_commands();
    h.handle_frame(ToHomepod::MicInUse { active: true });
    h.handle_frame(ToHomepod::MicInUse { active: true });
    assert_eq!(rx.try_recv().unwrap(), Command::PcMicInUse { active: true });
    assert!(rx.try_recv().is_err(), "no repeat");
    assert_eq!(h.state_json()["mic_in_use"], true);
    // A dropped stream releases the sign.
    let (id, _s) = h.open_stream(None);
    h.close_stream(id);
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::PcMicInUse { active: false }
    );
    assert_eq!(h.state_json()["mic_in_use"], false);
}

#[test]
fn clipboard_and_url_frames_are_validated() {
    let (h, _) = hub_in("cu", Some("t"));
    let (_id, mut rx) = h.open_stream(None);
    h.send_set_clipboard("hello").unwrap();
    assert!(h.send_set_clipboard("").is_err());
    h.send_open_url(" https://example.org/a ").unwrap();
    for bad in [
        "file:///etc/passwd",
        "javascript:x",
        "-oFoo",
        "https://a b",
        "ftp://x",
    ] {
        assert!(h.send_open_url(bad).is_err(), "{bad}");
    }
    assert_eq!(
        rx.try_recv().unwrap(),
        ToPc::SetClipboard {
            text: "hello".into()
        }
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        ToPc::OpenUrl {
            url: "https://example.org/a".into()
        }
    );
    assert!(rx.try_recv().is_err());
}

#[test]
fn later_items_become_open_or_chat() {
    use crate::services::matrix::LaterItem;
    let item = |id, text: &str| LaterItem {
        id,
        time: String::new(),
        text: text.into(),
    };
    let plan = plan_later(&[
        item(1, "read https://example.org/a, later"),
        item(2, "buy milk"),
        item(3, "see ftp://x and file:///etc/passwd"),
    ]);
    assert_eq!(
        plan[0],
        (1, LaterAction::Open("https://example.org/a".into()))
    );
    assert_eq!(plan[1], (2, LaterAction::Chat("buy milk".into())));
    assert_eq!(
        plan[2].1,
        LaterAction::Chat("see ftp://x and file:///etc/passwd".into())
    );
    assert_eq!(first_url("(http://a.b/c)"), Some("http://a.b/c".into()));
}

#[test]
fn locked_macros_are_held_back_but_locking_the_pc_is_not() {
    assert!(!macro_needs_unlock("lock"));
    for id in ["restart", "audio_switch", "screenshot_to_qr", "my_macro"] {
        assert!(macro_needs_unlock(id), "{id}");
    }
}

#[test]
fn wake_on_lan_packet() {
    assert_eq!(
        parse_mac("aa:BB:cc:00:11:22"),
        Some([0xaa, 0xbb, 0xcc, 0, 0x11, 0x22])
    );
    assert_eq!(
        parse_mac("aa-bb-cc-00-11-22"),
        Some([0xaa, 0xbb, 0xcc, 0, 0x11, 0x22])
    );
    for bad in [
        "",
        "aa:bb:cc:00:11",
        "aa:bb:cc:00:11:2",
        "aa:bb:cc:00:11:zz",
        "aabbcc001122",
    ] {
        assert_eq!(parse_mac(bad), None, "{bad:?}");
    }
    let p = magic_packet([1, 2, 3, 4, 5, 6]);
    assert_eq!(&p[..6], &[0xFF; 6]);
    assert_eq!(&p[6..12], &[1, 2, 3, 4, 5, 6]);
    assert_eq!(&p[96..], &[1, 2, 3, 4, 5, 6]);
}

#[test]
fn frames_use_the_shared_protocol() {
    let line = r#"{"v":1,"msg":{"type":"chat","text":"hello"}}"#;
    assert_eq!(
        decode_line::<ToHomepod>(line).unwrap().msg,
        ToHomepod::Chat {
            text: "hello".into()
        }
    );
    assert!(decode_line::<ToHomepod>(r#"{"v":2,"msg":{"type":"hello","version":"1"}}"#).is_err());
    assert!(decode_line::<ToHomepod>("nonsense").is_err());
    let git = ToHomepod::GitSyncResult {
        request_id: 1,
        repos: vec![RepoSync {
            path: "p".into(),
            branch: "b".into(),
            ahead: 0,
            behind: 2,
            dirty: 0,
            action: String::new(),
            error: None,
        }],
    };
    let (h, _) = hub_in("git", Some("t"));
    let mut rx = h.bus.subscribe();
    h.handle_frame(git);
    assert!(matches!(rx.try_recv().unwrap(), Event::Toast(t) if t.contains("1 behind")));
}
