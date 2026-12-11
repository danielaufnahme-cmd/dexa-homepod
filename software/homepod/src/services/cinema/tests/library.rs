//! Tests of the library scan, episode parsing, resume marks and the mpv command line.

use super::*;

pub(super) fn ep(p: &str) -> CinemaItem {
    parse_episode(Path::new(p)).unwrap_or_else(|| panic!("not parsed: {p}"))
}

#[test]
fn season_episode_markers() {
    assert_eq!(
        find_season_episode("Show.S02E05.720p").map(|(s, e, _)| (s, e)),
        Some((2, 5))
    );
    assert_eq!(
        find_season_episode("show s1e12").map(|(s, e, _)| (s, e)),
        Some((1, 12))
    );
    assert_eq!(
        find_season_episode("Show 3x07 Title").map(|(s, e, _)| (s, e)),
        Some((3, 7))
    );
    assert_eq!(find_season_episode("Film 1920x1080"), None);
    assert_eq!(find_season_episode("Passengers"), None);
    assert_eq!(find_season_episode("Seven"), None);
}

#[test]
fn season_directories() {
    assert_eq!(parse_season_dir("Season 2"), Some(2));
    assert_eq!(parse_season_dir("season02"), Some(2));
    assert_eq!(parse_season_dir("S03"), Some(3));
    assert_eq!(parse_season_dir("Staffel 4"), Some(4));
    assert_eq!(parse_season_dir("Specials"), Some(0));
    assert_eq!(parse_season_dir("Sopranos"), None);
    assert_eq!(parse_season_dir("Season"), None);
}

#[test]
fn episodes_from_folders_and_file_names() {
    let a = ep("Breaking Bad/Season 2/Breaking.Bad.S02E05.Breakage.720p.mkv");
    assert_eq!(
        (a.show.as_str(), a.season, a.episode),
        ("Breaking Bad", 2, 5)
    );
    assert_eq!(a.title, "Breakage");
    assert_eq!(
        a.id,
        "s:Breaking Bad/Season 2/Breaking.Bad.S02E05.Breakage.720p.mkv"
    );
    let b = ep("The Show/S01/03 - Pilot.mp4");
    assert_eq!(
        (b.show.as_str(), b.season, b.episode, b.title.as_str()),
        ("The Show", 1, 3, "Pilot")
    );
    let c = ep("Lone.Show.S03E10.mkv");
    assert_eq!(
        (c.show.as_str(), c.season, c.episode, c.title.as_str()),
        ("Lone Show", 3, 10, "Episode 10")
    );
    let d = ep("Anime/Season 1/Episode 7.mkv");
    assert_eq!((d.season, d.episode), (1, 7));
    assert!(parse_episode(Path::new("Show/notes.txt")).is_none());
    assert_eq!(
        clean_title("The.Matrix.1999.1080p.BluRay.x264"),
        "The Matrix 1999"
    );
    assert_eq!(clean_title("Some Film (2001)"), "Some Film (2001)");
}

#[test]
fn scans_a_fake_library_and_finds_the_next_episode() {
    let dir = std::env::temp_dir().join(format!("homepod-cinema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (m, s) = (dir.join("Movies"), dir.join("Series"));
    for f in [
        "Movies/The.Matrix.1999.1080p.mkv",
        "Movies/sub/Alien (1979).mp4",
        "Movies/readme.txt",
        "Series/Show A/Season 1/Show.A.S01E02.mkv",
        "Series/Show A/Season 1/Show.A.S01E01.mkv",
        "Series/Show A/Season 2/Show.A.S02E01.mkv",
        "Series/Show B/b.1x01.avi",
        "Series/.hidden/x.mkv",
    ] {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"").unwrap();
    }
    let lib = build_library(&m, &s);
    assert_eq!(
        lib.movies
            .iter()
            .map(|x| x.title.as_str())
            .collect::<Vec<_>>(),
        ["Alien (1979)", "The Matrix 1999"]
    );
    assert_eq!(lib.shows.len(), 2);
    let a = &lib.shows[0];
    assert_eq!((a.name.as_str(), a.seasons.len()), ("Show A", 2));
    assert_eq!(
        a.seasons[0]
            .episodes
            .iter()
            .map(|e| e.episode)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert!(a.seasons[0].episodes[0].path.ends_with("Show.A.S01E01.mkv"));
    assert_eq!(
        next_episode(&lib, &a.seasons[0].episodes[1].id)
            .unwrap()
            .season,
        2
    );
    assert!(next_episode(&lib, &a.seasons[1].episodes[0].id).is_none());
    assert!(next_episode(&lib, "m:x").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resume_and_watched_marks() {
    let mut m = Mark::default();
    update_mark(&mut m, 2.0, 7200.0);
    assert_eq!(m.position_s, 0.0);
    update_mark(&mut m, 1800.0, 7200.0);
    assert_eq!((m.position_s, m.watched), (1800.0, false));
    assert_eq!(resume_point(Some(&m)), 1797.0);
    update_mark(&mut m, 7150.0, 7200.0);
    assert!(m.watched);
    assert_eq!(m.position_s, 0.0);
    assert_eq!(resume_point(Some(&m)), 0.0);
    assert_eq!(resume_point(None), 0.0);
    let short = Mark {
        position_s: 5.0,
        ..Default::default()
    };
    assert_eq!(resume_point(Some(&short)), 0.0);
}

#[test]
fn mpv_argv_is_exact() {
    let cfg = MoviesConfig::default();
    let a = build_mpv_argv("/m/film.mkv", 12.34, "/run/x.sock", &cfg);
    assert_eq!(&a[..3], ["--hwdec=auto", "--fs", "--no-terminal"]);
    assert!(a.contains(&"--input-ipc-server=/run/x.sock".to_string()));
    assert!(a.contains(&"--start=12.3".to_string()));
    assert_eq!(&a[a.len() - 2..], ["--", "/m/film.mkv"]);
    assert!(!a
        .iter()
        .any(|x| x.starts_with("--vo") || x.starts_with("--drm") || x.starts_with("--fs-screen")));
    let drm = MoviesConfig {
        vo: "drm".into(),
        output: "hdmi".into(),
        ..Default::default()
    };
    let a = build_mpv_argv("/m/f.mkv", 0.0, "/s", &drm);
    assert!(
        a.contains(&"--vo=drm".to_string()) && a.contains(&"--drm-connector=HDMI-A-1".to_string())
    );
    assert!(!a.iter().any(|x| x.starts_with("--start")));
    let evil = MoviesConfig {
        vo: "gpu --script=/tmp/x.lua".into(),
        output_name: "-x".into(),
        slang: "--sub-file=/etc/passwd".into(),
        ..Default::default()
    };
    let a = build_mpv_argv("/m/f.mkv", 0.0, "/s", &evil);
    assert!(!a
        .iter()
        .any(|x| x.contains("script") || x.contains("sub-file") || x.starts_with("--fs-screen")));
    // a file name starting with "-" cannot become an option
    assert_eq!(
        &build_mpv_argv("-evil.mkv", 0.0, "/s", &cfg)[a.len() - 2..][0],
        "--"
    );
}

#[test]
fn parses_ipc_lines_and_controls() {
    assert_eq!(
        parse_mpv_line(r#"{"event":"property-change","id":1,"name":"time-pos","data":12.5}"#),
        MpvMsg::Prop("time-pos".into(), json!(12.5))
    );
    assert_eq!(
        parse_mpv_line(r#"{"event":"end-file","reason":"eof"}"#),
        MpvMsg::EndFile("eof".into())
    );
    assert_eq!(parse_mpv_line(r#"{"error":"success"}"#), MpvMsg::Other);
    assert_eq!(parse_mpv_line("garbage"), MpvMsg::Other);
    let mut pb = CinemaPlayback::default();
    assert!(apply_prop(&mut pb, "time-pos", &json!(3.0)));
    assert!(!apply_prop(&mut pb, "time-pos", &json!(3.0)));
    assert!(apply_prop(&mut pb, "pause", &json!(true)) && pb.state == "paused");
    let tracks = json!([{"id":1,"type":"video"},{"id":1,"type":"audio","lang":"eng","selected":true},{"id":2,"type":"sub","title":"English","lang":"en"}]);
    assert!(apply_prop(&mut pb, "track-list", &tracks));
    assert_eq!((pb.audio_tracks.len(), pb.subtitle_tracks.len()), (1, 1));
    assert!(pb.audio_tracks[0].selected);
    assert_eq!(
        ctl_to_mpv("seek", -10.0).unwrap(),
        json!({"command":["seek",-10.0,"relative"]})
    );
    assert!(ctl_to_mpv("seek", 1e9).is_none());
    assert!(ctl_to_mpv("volume", 300.0).is_none());
    assert!(ctl_to_mpv("rm -rf", 0.0).is_none());
    assert_eq!(ctl_to_mpv("subtitle", -1.0).unwrap()["command"][2], "no");
}

#[test]
fn default_dirs_fall_back_to_the_data_dir() {
    let d = Path::new("/data");
    assert_eq!(
        pick_dir("/var/lib/homepod/Nope-Does-Not-Exist", d, "Movies"),
        PathBuf::from("/data/Movies")
    );
    assert_eq!(
        pick_dir("/mnt/disk/Films", d, "Movies"),
        PathBuf::from("/mnt/disk/Films")
    );
}
