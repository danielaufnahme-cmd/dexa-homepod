//! Tests of the music library: names, eviction, queue, Subsonic parsing and WebDAV sync.

use super::*;

fn track(id: &str) -> Track {
    Track {
        id: id.into(),
        title: format!("T {id}"),
        artist: "A".into(),
        album: "Al".into(),
        cover_url: String::new(),
        duration_s: 100.0,
    }
}

fn ev(id: &str, bytes: u64, pinned: bool, played: i64) -> EvictView {
    EvictView {
        id: id.into(),
        bytes,
        pinned,
        last_played: played,
    }
}

#[test]
fn md5_known_vectors() {
    assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(
        md5_hex(b"The quick brown fox jumps over the lazy dog"),
        "9e107d9d372bb6826bd81d3542a419d6"
    );
    // The example of the Subsonic API doc: password "sesame", salt "c19b2d".
    assert_eq!(md5_hex(b"sesamec19b2d"), "26719a1196d2a940705a59634eb18eab");
}

#[test]
fn subsonic_auth_never_sends_the_password() {
    let p = subsonic_auth("joe", "sesame", "c19b2d");
    assert!(p.contains(&("t".into(), "26719a1196d2a940705a59634eb18eab".into())));
    assert!(p.contains(&("s".into(), "c19b2d".into())));
    assert!(p.iter().all(|(k, v)| k != "p" && v != "sesame"));
}

#[test]
fn parses_subsonic_answers() {
    let list: Value = serde_json::json!({"subsonic-response": {"status": "ok", "albumList2": {"album": [{"id": "a1"}, {"id": "a2"}]}}});
    assert_eq!(parse_album_list(&list).unwrap(), ["a1", "a2"]);
    let album: Value = serde_json::json!({"subsonic-response": {"status": "ok", "album": {"song": [
        {"id": "s1", "title": "One", "artist": "X", "album": "Y", "duration": 200, "size": 5000000, "suffix": "mp3"},
        {"id": "d1", "isDir": true}
    ]}}});
    let songs = parse_album(&album).unwrap();
    assert_eq!(songs.len(), 1);
    assert_eq!(songs[0].bytes, 5_000_000);
    let bad: Value = serde_json::json!({"subsonic-response": {"status": "failed", "error": {"message": "Wrong username or password"}}});
    assert!(parse_album_list(&bad)
        .unwrap_err()
        .to_string()
        .contains("Wrong username"));
}

#[test]
fn file_names_cannot_traverse() {
    for bad in [
        "../../etc/passwd",
        "a/b",
        "..\\x",
        "\0",
        ".hidden",
        "  ",
        "",
        "con:",
    ] {
        let n = safe_name(bad);
        assert!(
            !n.contains('/')
                && !n.contains('\\')
                && !n.starts_with('.')
                && !n.is_empty()
                && !n.contains(':'),
            "{bad:?} -> {n:?}"
        );
    }
    let t = Track {
        id: "../x/y".into(),
        title: "../../evil".into(),
        artist: "a/b".into(),
        ..track("1")
    };
    let n = track_file_name(&t, "mp3");
    assert!(!n.contains('/') && n.ends_with(".mp3"));
    assert!(track_file_name(&t, "exe").ends_with(".m4a"));
    assert!(is_safe_rel("server/Album/a.mp3"));
    for bad in ["", "../a", "/etc/passwd", "a/../../b", "./a/.."] {
        assert!(!is_safe_rel(bad), "{bad:?}");
    }
}

#[test]
fn eviction_is_least_recently_played_and_spares_pins() {
    let e = [
        ev("old", 40, false, 1),
        ev("pin", 40, true, 0),
        ev("mid", 40, false, 5),
        ev("new", 40, false, 9),
        ev("playing", 40, false, 0),
    ];
    // Budget 100 for the 4 unpinned (160 now): free 60+ => oldest first, but "playing" is protected.
    let (out, fits) = plan_eviction(&e, 100, 0, &["playing".into()]);
    assert_eq!(out, ["old", "mid"]);
    assert!(fits);
    // Incoming data counts.
    let (out, _) = plan_eviction(&e, 100, 40, &["playing".into()]);
    assert_eq!(out, ["old", "mid", "new"]);
    // Nothing evictable but pinned: does not fit, evicts nothing pinned.
    let (out, fits) = plan_eviction(
        &[ev("p", 500, true, 0), ev("q", 500, true, 0)],
        100,
        10,
        &[],
    );
    assert!(out.is_empty());
    assert!(fits, "pinned songs do not count against the budget");
    let (out, fits) = plan_eviction(&[ev("a", 50, false, 0)], 10, 0, &["a".into()]);
    assert!(out.is_empty() && !fits);
    assert_eq!(
        plan_eviction(&e, 0, 1 << 40, &[]),
        (vec![], true),
        "0 = no limit"
    );
}

#[test]
fn download_state_machine_retries_then_fails_then_retries_by_hand() {
    let mut q = QueueItem::new(track("1"), true, "yt", "", 0);
    assert!(q.due(0));
    q.start();
    assert_eq!(q.state, DlState::Downloading);
    assert!(!q.due(1000));
    q.progress(50, 100);
    assert_eq!((q.bytes_done, q.bytes_total), (50, 100));
    q.fail("net down", 1000);
    assert_eq!((q.state, q.tries, q.not_before), (DlState::Queued, 1, 1030));
    assert!(!q.due(1029) && q.due(1030));
    q.start();
    q.fail("net down", 2000);
    assert_eq!(q.not_before, 2000 + 120);
    q.start();
    q.fail("net down", 3000);
    assert_eq!(q.state, DlState::Failed);
    assert!(!q.due(i64::MAX));
    q.retry();
    assert_eq!((q.state, q.tries, q.not_before), (DlState::Queued, 0, 0));
    assert!(q.error.is_empty());
}

#[test]
fn rsync_argv_is_safe() {
    let a = rsync_argv("me@nas.lan:/music", Path::new("/data/music/server")).unwrap();
    assert_eq!(a[0], "rsync");
    assert!(a.contains(&"--partial".to_string()));
    let e = a.iter().position(|x| x == "-e").unwrap();
    assert_eq!(a[e + 1], "ssh -o BatchMode=yes -o ConnectTimeout=15");
    let n = a.len();
    assert_eq!(a[n - 3], "--");
    assert_eq!(a[n - 2], "me@nas.lan:/music/");
    assert_eq!(a[n - 1], "/data/music/server/");
    assert!(!a.iter().any(|x| x == "--delete"));
    for bad in [
        "-oProxyCommand=x:/a",
        "nas",
        "host:",
        "a b:/x",
        "host:/x\nrm",
    ] {
        assert!(rsync_argv(bad, Path::new("/d")).is_none(), "{bad:?}");
    }
}

#[test]
fn file_titles() {
    assert_eq!(
        split_file_title("Artist - Song [abc123]"),
        ("Artist".into(), "Song".into())
    );
    assert_eq!(
        split_file_title("Just a title"),
        ("".into(), "Just a title".into())
    );
}

fn lib(tag: &str, budget_gb: f64) -> (Library, PathBuf) {
    let dir = std::env::temp_dir().join(format!("homepod-lib-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cfg = MusicLibConfig {
        library_budget_gb: budget_gb,
        ..Default::default()
    };
    (
        Library::new_in(&dir, &cfg, MusicServerConfig::default()),
        dir,
    )
}

#[test]
fn library_lifecycle_pin_evict_restart() {
    let (l, dir) = lib("life", 0.0);
    std::fs::create_dir_all(l.dir()).unwrap();
    for (id, played) in [("a", 1i64), ("b", 2), ("c", 3)] {
        std::fs::write(l.dir().join(format!("{id}.mp3")), vec![0u8; 100]).unwrap();
        l.add_entry(track(id), &format!("{id}.mp3"), "played", false)
            .unwrap();
        l.store
            .lock()
            .unwrap()
            .entries
            .iter_mut()
            .find(|e| e.track.id == id)
            .unwrap()
            .last_played = played;
    }
    assert!(l.set_pinned("a", true));
    assert!(l.find("a").is_some() && l.find("zzz").is_none());
    let mut l2 = l;
    l2.budget = 150; // room for one unpinned song of 100 bytes
    *l2.current.lock().unwrap() = Some("c".into());
    let n = l2.enforce_budget(0);
    assert_eq!(n, 1, "b goes: a is pinned, c is playing");
    assert!(l2.find("a").is_some() && l2.find("c").is_some() && l2.find("b").is_none());
    assert!(!l2.dir.join("b.mp3").exists());
    // Playing track cannot be removed by hand either.
    assert!(!l2.remove("c"));
    assert!(l2.remove("a"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn enqueue_dedups_and_queue_survives_restart() {
    let (l, dir) = lib("queue", 1.0);
    assert!(l.enqueue(track("x"), false, "yt", "", 0));
    assert!(
        !l.enqueue(track("x"), true, "yt", "", 0),
        "already queued: only pins"
    );
    assert!(l.queue()[0].pin);
    assert!(!l.enqueue(track("sleep:rain"), false, "yt", "", 0));
    l.next_due().unwrap();
    assert_eq!(l.queue()[0].state, DlState::Downloading);
    let again = Library::new_in(
        &dir,
        &MusicLibConfig::default(),
        MusicServerConfig::default(),
    );
    assert_eq!(
        again.queue()[0].state,
        DlState::Queued,
        "a download that was running starts over (resumes)"
    );
    assert_eq!(again.cancel_queue(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scan_folder_adds_audio_only_and_stays_inside() {
    let (l, dir) = lib("scan", 0.0);
    let sub = l.dir().join("server/Album");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("Artist - Song.mp3"), b"x").unwrap();
    std::fs::write(sub.join("cover.jpg"), b"x").unwrap();
    std::fs::write(sub.join(".hidden.mp3"), b"x").unwrap();
    assert_eq!(l.scan_folder("server", true), 1);
    assert_eq!(l.scan_folder("server", true), 0, "incremental");
    let t = &l.tracks()[0];
    assert_eq!(
        (
            t.track.artist.as_str(),
            t.track.title.as_str(),
            t.track.album.as_str()
        ),
        ("Artist", "Song", "Album")
    );
    assert!(t.pinned && t.file.starts_with("server/"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- WebDAV

fn multistatus(items: &[(&str, bool, Option<u64>, &str)]) -> String {
    let mut s = String::from("<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\">");
    for (href, dir, size, etag) in items {
        s.push_str("<D:response><D:href>");
        s.push_str(href);
        s.push_str("</D:href><D:propstat><D:prop>");
        s.push_str(if *dir {
            "<D:resourcetype><D:collection/></D:resourcetype>"
        } else {
            "<D:resourcetype/>"
        });
        if let Some(n) = size {
            s.push_str(&format!("<D:getcontentlength>{n}</D:getcontentlength>"));
        }
        s.push_str(&format!("<D:getetag>{etag}</D:getetag><D:getlastmodified>Mon, 01 Jan 2024 10:00:00 GMT</D:getlastmodified>"));
        s.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
    }
    s.push_str("</D:multistatus>");
    s
}

struct FakeDav {
    base: String,
    seen: Arc<Mutex<Vec<(String, String, bool)>>>, // method, path, had Authorization
}

/// Tiny HTTP server on 127.0.0.1: `routes` maps "METHOD /path" to (status, body).
fn fake_dav(routes: Vec<(&'static str, u16, Vec<u8>)>) -> FakeDav {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/music/", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for conn in l.incoming() {
            let Ok(mut c) = conn else { break };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            if r.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (method, path) = (
                parts.next().unwrap_or("").to_owned(),
                parts.next().unwrap_or("").to_owned(),
            );
            let (mut len, mut auth) = (0usize, false);
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                let low = h.to_lowercase();
                if let Some(v) = low.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                auth |= low.starts_with("authorization: basic ");
            }
            let mut body = vec![0u8; len];
            let _ = r.read_exact(&mut body);
            seen2
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), auth));
            let key = format!("{method} {path}");
            let (status, out) = routes
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, s, b)| (*s, b.clone()))
                .unwrap_or((404, b"nope".to_vec()));
            let status_text = if status == 207 {
                "Multi-Status"
            } else if status == 200 {
                "OK"
            } else {
                "Not Found"
            };
            let _ = write!(c, "HTTP/1.1 {status} {status_text}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
            let _ = c.write_all(&out);
        }
    });
    FakeDav { base, seen }
}

fn base_url() -> url::Url {
    url::Url::parse("http://h:8080/music/").unwrap()
}

#[test]
fn parses_propfind_listing() {
    let xml = multistatus(&[
        ("/music/", true, None, "\"d\""),
        ("/music/Album%20One/", true, None, "\"a\""),
        ("/music/Artist%20-%20Song.mp3", false, Some(1234), "\"e1\""),
    ]);
    let (e, rejected) = parse_propfind(&xml, &base_url());
    assert_eq!(rejected, 0);
    assert_eq!(e.len(), 3);
    assert!(e[0].rel.is_empty() && e[0].is_dir);
    assert_eq!(e[1].rel, ["Album One"]);
    assert!(e[1].is_dir);
    assert_eq!(e[2].rel, ["Artist - Song.mp3"]);
    assert_eq!(
        (e[2].size, e[2].etag.as_str(), e[2].is_dir),
        (Some(1234), "\"e1\"", false)
    );
    assert_eq!(e[2].modified, "Mon, 01 Jan 2024 10:00:00 GMT");
    // No prefix at all and an absolute href are fine too.
    let plain = "<multistatus xmlns=\"DAV:\"><response><href>http://h:8080/music/x.flac</href><propstat><prop><getcontentlength>5</getcontentlength></prop></propstat></response></multistatus>";
    let (e, _) = parse_propfind(plain, &base_url());
    assert_eq!(
        (e[0].rel.clone(), e[0].size),
        (vec!["x.flac".to_owned()], Some(5))
    );
}

#[test]
fn rejects_traversal_and_foreign_hrefs() {
    let b = base_url();
    for bad in [
        "/music/../etc/passwd",
        "/music/a/%2e%2e/b.mp3",
        "/music/%2E%2E/x.mp3",
        "/other/x.mp3",
        "/x.mp3",
        "http://evil.example/music/x.mp3",
        "http://h:9999/music/x.mp3",
        "/music/a%2Fb.mp3",
        "/music/a%5Cb.mp3",
        "../x.mp3",
    ] {
        assert_eq!(dav_rel_path(bad, &b), None, "{bad}");
    }
    assert_eq!(
        dav_rel_path("/music/a/b%20c.mp3", &b),
        Some(vec!["a".into(), "b c.mp3".into()])
    );
    let xml = multistatus(&[
        ("/music/../secret.mp3", false, Some(1), "\"x\""),
        ("/music/ok.mp3", false, Some(1), "\"y\""),
    ]);
    let (e, rejected) = parse_propfind(&xml, &b);
    assert_eq!((e.len(), rejected), (1, 1));
}

#[test]
fn unchanged_rule_uses_size_and_etag_or_date() {
    let e = DavEntry {
        rel: vec![],
        is_dir: false,
        size: Some(10),
        etag: "\"a\"".into(),
        modified: "m".into(),
    };
    let seen = DavSeen {
        size: 10,
        etag: "\"a\"".into(),
        modified: "m".into(),
    };
    assert!(dav_unchanged(Some(10), Some(&seen), &e));
    assert!(
        !dav_unchanged(Some(9), Some(&seen), &e),
        "local file changed"
    );
    assert!(!dav_unchanged(None, Some(&seen), &e), "file missing");
    assert!(!dav_unchanged(Some(10), None, &e), "never seen");
    assert!(!dav_unchanged(
        Some(10),
        Some(&seen),
        &DavEntry {
            etag: "\"b\"".into(),
            ..e.clone()
        }
    ));
    assert!(!dav_unchanged(
        Some(10),
        Some(&seen),
        &DavEntry {
            size: Some(11),
            ..e.clone()
        }
    ));
    let no_etag = DavEntry {
        etag: String::new(),
        ..e.clone()
    };
    let seen2 = DavSeen {
        etag: String::new(),
        ..seen.clone()
    };
    assert!(dav_unchanged(Some(10), Some(&seen2), &no_etag));
    assert!(!dav_unchanged(
        Some(10),
        Some(&seen2),
        &DavEntry {
            modified: "n".into(),
            ..no_etag
        }
    ));
}

#[tokio::test]
async fn webdav_downloads_skips_unchanged_and_never_deletes() {
    let root = multistatus(&[
        ("/music/", true, None, "\"r\""),
        ("/music/Album/", true, None, "\"a\""),
        ("/music/top.mp3", false, Some(5), "\"t1\""),
        ("/music/notes.txt", false, Some(3), "\"n\""),
        ("/music/../escape.mp3", false, Some(4), "\"x\""),
        ("/music/big.flac", false, Some(5000), "\"b\""),
    ]);
    let album = multistatus(&[
        ("/music/Album/", true, None, "\"a\""),
        ("/music/Album/song%20one.flac", false, Some(7), "\"s1\""),
    ]);
    let srv = fake_dav(vec![
        ("PROPFIND /music/", 207, root.into_bytes()),
        ("PROPFIND /music/Album/", 207, album.into_bytes()),
        ("GET /music/top.mp3", 200, b"hello".to_vec()),
        ("GET /music/Album/song%20one.flac", 200, b"1234567".to_vec()),
        ("GET /music/big.flac", 200, vec![0u8; 5000]),
        ("GET /escape.mp3", 200, b"evil".to_vec()),
    ]);
    let dir = std::env::temp_dir().join(format!("dav-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let dest = dir.join("server");
    let http = reqwest::Client::new();

    let r = webdav_sync(&http, &srv.base, "joe", "s3cret", &dest, 1000)
        .await
        .unwrap();
    assert_eq!(
        (r.downloaded, r.unchanged, r.rejected, r.too_large, r.failed),
        (2, 0, 1, 1, 0),
        "{r:?}"
    );
    assert_eq!(std::fs::read(dest.join("top.mp3")).unwrap(), b"hello");
    assert_eq!(
        std::fs::read(dest.join("Album/song one.flac")).unwrap(),
        b"1234567"
    );
    assert!(!dest.join("notes.txt").exists() && !dest.join("big.flac").exists());
    assert!(!dir.join("escape.mp3").exists() && !dest.join("escape.mp3").exists());
    // No temp files left behind.
    let leftovers: Vec<_> = std::fs::read_dir(&dest)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
        .collect();
    assert!(leftovers.is_empty());
    assert!(
        srv.seen.lock().unwrap().iter().all(|(_, _, auth)| *auth),
        "login not sent"
    );
    assert!(
        !srv.seen
            .lock()
            .unwrap()
            .iter()
            .any(|(_, p, _)| p.contains("escape")),
        "traversal href was requested"
    );

    // Second run: same ETags, so nothing is fetched again; local-only files stay.
    std::fs::write(dest.join("mine.mp3"), b"local only").unwrap();
    let gets_before = srv
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _, _)| m == "GET")
        .count();
    let r = webdav_sync(&http, &srv.base, "joe", "s3cret", &dest, 1000)
        .await
        .unwrap();
    assert_eq!((r.downloaded, r.unchanged), (0, 2), "{r:?}");
    let gets_after = srv
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _, _)| m == "GET")
        .count();
    assert_eq!(
        gets_before, gets_after,
        "unchanged files were downloaded again"
    );
    assert!(dest.join("mine.mp3").exists());
    assert!(!r.summary().contains("s3cret"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn webdav_login_failure_is_an_error() {
    let srv = fake_dav(vec![("PROPFIND /music/", 401, b"no".to_vec())]);
    let dir = std::env::temp_dir().join(format!("dav-auth-{}", std::process::id()));
    let e = webdav_sync(
        &reqwest::Client::new(),
        &srv.base,
        "joe",
        "pw-secret",
        &dir.join("server"),
        1000,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("refused the login"), "{e}");
    assert!(!format!("{e:#}").contains("pw-secret"));
    let _ = std::fs::remove_dir_all(&dir);
}
