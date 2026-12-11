//! Unit tests for the wire format and helpers.

use serde::{de::DeserializeOwned, Serialize};

use crate::*;

fn roundtrip_pc<T>(msg: T)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug + Clone,
{
    let line = encode_line(&Frame::new(msg.clone())).unwrap();
    assert!(!line.contains('\n'));
    let back: Frame<T> = decode_line(&line).unwrap();
    assert_eq!(back.msg, msg);
    assert_eq!(back.v, PROTOCOL_VERSION);
}

#[test]
fn every_to_homepod_message_roundtrips() {
    roundtrip_pc(ToHomepod::Hello {
        version: "0.1.0".into(),
    });
    roundtrip_pc(ToHomepod::Telemetry {
        cpu_temp_c: Some(51.5),
        gpu_temp_c: None,
        ram_used_mb: 9000,
        ram_total_mb: 32000,
        load: [0.5, 0.4, 0.3],
        vram_used_mb: 4096,
        vram_total_mb: 16384,
    });
    roundtrip_pc(ToHomepod::JobDone {
        command: "make".into(),
        exit_code: 2,
        duration_ms: 1234,
    });
    roundtrip_pc(ToHomepod::Chat {
        text: "hi \"there\"\nline2".into(),
    });
    roundtrip_pc(ToHomepod::Drop {
        kind: DropKind::Link,
        content: "https://x.y".into(),
    });
    roundtrip_pc(ToHomepod::Clipboard {
        entries: vec![ClipEntry { text: "a".into() }],
    });
    roundtrip_pc(ToHomepod::MacroResult {
        id: "lock".into(),
        ok: true,
        message: String::new(),
    });
    roundtrip_pc(ToHomepod::RestartResult {
        ok: false,
        message: "disabled".into(),
    });
    roundtrip_pc(ToHomepod::ControlResult {
        what: "brightness".into(),
        ok: true,
        message: "".into(),
    });
    roundtrip_pc(ToHomepod::ScreenshotReply {
        request_id: 7,
        ok: true,
        png_base64: Some(encode_png(&[1, 2, 3]).unwrap()),
        error: None,
    });
    roundtrip_pc(ToHomepod::MicInUse { active: true });
    roundtrip_pc(ToHomepod::MicInUse { active: false });
    roundtrip_pc(ToHomepod::GitSyncResult {
        request_id: 0,
        repos: vec![RepoSync {
            path: "/home/a/b".into(),
            branch: "main".into(),
            ahead: 1,
            behind: 2,
            dirty: 3,
            action: "none".into(),
            error: None,
        }],
    });
}

#[test]
fn every_to_pc_message_roundtrips() {
    roundtrip_pc(ToPc::Ping);
    roundtrip_pc(ToPc::Chat {
        text: "hallo".into(),
    });
    roundtrip_pc(ToPc::Macro { id: "lock".into() });
    roundtrip_pc(ToPc::Restart);
    roundtrip_pc(ToPc::Brightness {
        output: "DP-4".into(),
        percent: 40,
    });
    roundtrip_pc(ToPc::NightLight {
        on: true,
        temperature: 3700,
    });
    roundtrip_pc(ToPc::Screenshot { request_id: 9 });
    roundtrip_pc(ToPc::VoiceNote {
        markdown: "# Idee".into(),
        created: "2026-12-09T10:15:00Z".into(),
    });
    roundtrip_pc(ToPc::GitSync { request_id: 3 });
    roundtrip_pc(ToPc::Wheel { delta: -3 });
    roundtrip_pc(ToPc::Volume { percent: 55 });
    roundtrip_pc(ToPc::SetClipboard {
        text: "line1\nline2 \"q\"".into(),
    });
    roundtrip_pc(ToPc::OpenUrl {
        url: "https://example.org/a?b=c".into(),
    });
}

#[test]
fn wire_format_is_stable() {
    let line = encode_line(&Frame::new(ToPc::Brightness {
        output: "DP-4".into(),
        percent: 30,
    }))
    .unwrap();
    assert_eq!(
        line,
        r#"{"v":1,"msg":{"type":"brightness","output":"DP-4","percent":30}}"#
    );
    let m: Frame<ToPc> = decode_line(r#"{"v":1,"msg":{"type":"ping"}}"#).unwrap();
    assert_eq!(m.msg, ToPc::Ping);
}

#[test]
fn night_light_temperature_has_default() {
    let m: Frame<ToPc> = decode_line(r#"{"v":1,"msg":{"type":"night_light","on":true}}"#).unwrap();
    assert_eq!(
        m.msg,
        ToPc::NightLight {
            on: true,
            temperature: 4500
        }
    );
}

#[test]
fn wrong_version_and_garbage_are_rejected() {
    assert_eq!(
        decode_line::<ToPc>(r#"{"v":2,"msg":{"type":"ping"}}"#).unwrap_err(),
        LinkError::Version(2)
    );
    assert!(matches!(
        decode_line::<ToPc>("not json"),
        Err(LinkError::Malformed(_))
    ));
    assert!(matches!(
        decode_line::<ToPc>(r#"{"v":1,"msg":{"type":"run_shell","cmd":"x"}}"#),
        Err(LinkError::Malformed(_))
    ));
}

#[test]
fn new_variants_have_a_stable_wire_format_and_old_builds_reject_them_cleanly() {
    let l = encode_line(&Frame::new(ToHomepod::MicInUse { active: true })).unwrap();
    assert_eq!(l, r#"{"v":1,"msg":{"type":"mic_in_use","active":true}}"#);
    let l = encode_line(&Frame::new(ToPc::OpenUrl {
        url: "https://a.b".into(),
    }))
    .unwrap();
    assert_eq!(
        l,
        r#"{"v":1,"msg":{"type":"open_url","url":"https://a.b"}}"#
    );
    let l = encode_line(&Frame::new(ToPc::SetClipboard { text: "x".into() })).unwrap();
    assert_eq!(l, r#"{"v":1,"msg":{"type":"set_clipboard","text":"x"}}"#);
    // The protocol version did not change, and every older message still parses.
    assert_eq!(PROTOCOL_VERSION, 1);
    assert!(decode_line::<ToHomepod>(r#"{"v":1,"msg":{"type":"hello","version":"0.1"}}"#).is_ok());
    // A build that predates a variant sees an unknown type: a clean Malformed error, no panic.
    assert!(matches!(
        decode_line::<ToPc>(r#"{"v":1,"msg":{"type":"open_url_v9","url":"x"}}"#),
        Err(LinkError::Malformed(_))
    ));
}

#[test]
fn open_url_validation() {
    for ok in [
        "http://a.b",
        "https://example.org/x?y=1#z",
        "HTTPS://Example.org",
        "http://10.0.0.1:8080/",
    ] {
        assert!(valid_open_url(ok), "{ok}");
    }
    for bad in [
        "",
        "ftp://a.b",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "xdg-open://x",
        "https://",
        "https:///x",
        "http://a b",
        "https://a.b/\nx",
        "-oFoo",
        "--version",
        "https://@evil",
        "mailto:a@b.c",
        "//a.b",
        "https://a.b/\u{7}",
    ] {
        assert!(!valid_open_url(bad), "{bad:?}");
    }
    assert!(!valid_open_url(&format!(
        "https://a.b/{}",
        "x".repeat(MAX_URL_BYTES)
    )));
}

#[test]
fn oversize_frames_are_rejected() {
    let big = "x".repeat(MAX_FRAME_BYTES + 1);
    assert!(matches!(
        decode_line::<ToPc>(&big),
        Err(LinkError::TooLarge(_))
    ));
}

#[test]
fn png_cap_and_base64() {
    assert_eq!(
        decode_png(&encode_png(b"\x89PNG").unwrap()).unwrap(),
        b"\x89PNG"
    );
    let too_big = vec![0u8; MAX_SCREENSHOT_PNG_BYTES + 1];
    assert!(matches!(encode_png(&too_big), Err(LinkError::TooLarge(_))));
    assert!(decode_png("!!!").is_err());
}

#[test]
fn clipboard_is_capped() {
    let mut v: Vec<ClipEntry> = (0..30)
        .map(|i| ClipEntry {
            text: format!("e{i}"),
        })
        .collect();
    v.insert(
        0,
        ClipEntry {
            text: "x".repeat(MAX_CLIPBOARD_ENTRY_BYTES + 1),
        },
    );
    v.insert(1, ClipEntry { text: "  ".into() });
    let c = cap_clipboard(v);
    assert_eq!(c.len(), MAX_CLIPBOARD_ENTRIES);
    assert_eq!(c[0].text, "e0");
}

#[test]
fn status_tolerates_missing_and_extra_fields() {
    let s: HomepodStatus = serde_json::from_str(r#"{"protocol":1,"future":true}"#).unwrap();
    assert_eq!(s.protocol, 1);
    assert!(s.battery_percent.is_none());
    let s: HomepodStatus = serde_json::from_str(
        r#"{"protocol":1,"battery_percent":80,"charging":true,"now_playing":{"title":"T","playing":true}}"#,
    )
    .unwrap();
    assert_eq!(s.now_playing.unwrap().title, "T");
}
