//! Tests of `toolbox`.

use super::*;
use crate::services::tooltypes::{CinemaSeason, CinemaShow};

fn ep(show: &str, season: u32, episode: u32, title: &str, pos: f64, watched: bool) -> CinemaItem {
    CinemaItem {
        id: format!("s:{show}/{season}/{episode}"),
        kind: "episode".into(),
        title: title.into(),
        show: show.into(),
        season,
        episode,
        position_s: pos,
        watched,
        ..Default::default()
    }
}

fn lib() -> CinemaLibrary {
    CinemaLibrary {
        movies: vec![
            CinemaItem {
                id: "m:a".into(),
                kind: "movie".into(),
                title: "The Matrix 1999".into(),
                ..Default::default()
            },
            CinemaItem {
                id: "m:b".into(),
                kind: "movie".into(),
                title: "Alien".into(),
                ..Default::default()
            },
        ],
        shows: vec![CinemaShow {
            name: "Breaking Bad".into(),
            seasons: vec![CinemaSeason {
                number: 1,
                episodes: vec![
                    ep("Breaking Bad", 1, 1, "Pilot", 0.0, true),
                    ep("Breaking Bad", 1, 2, "Cat's in the Bag", 300.0, false),
                    ep(
                        "Breaking Bad",
                        1,
                        3,
                        "And the Bag's in the River",
                        0.0,
                        false,
                    ),
                ],
            }],
        }],
        ..Default::default()
    }
}

#[test]
fn titles_are_found_by_name() {
    let l = lib();
    assert_eq!(find_title(&l, "alien").unwrap().id, "m:b");
    assert_eq!(find_title(&l, "matrix").unwrap().id, "m:a");
    assert_eq!(find_title(&l, "breaking bad s01e03").unwrap().episode, 3);
    assert_eq!(
        find_title(&l, "breaking bad").unwrap().episode,
        2,
        "continues where it stopped"
    );
    assert_eq!(find_title(&l, "Pilot").unwrap().episode, 1);
    assert!(find_title(&l, "nothing here").is_none() && find_title(&l, " ").is_none());
}

#[test]
fn names_match_uniquely() {
    let n: Vec<String> = ["Firefox", "Firefox Developer", "Spotify"]
        .map(String::from)
        .to_vec();
    assert_eq!(unique_match(&n, "spot").unwrap(), "Spotify");
    assert_eq!(unique_match(&n, "firefox").unwrap(), "Firefox");
    assert!(unique_match(&n, "fire")
        .unwrap_err()
        .contains("More than one"));
    assert!(unique_match(&n, "zzz").is_err() && unique_match(&n, "").is_err());
}

#[test]
fn every_toolbox_schema_is_valid() {
    let all: Vec<Box<dyn Tool>> = vec![
        Box::new(SshTunnelsTool),
        Box::new(CinemaTool),
        Box::new(UsbEjectTool),
        Box::new(MixerTool),
        Box::new(HotspotTool),
    ];
    for t in all {
        let sp = t.spec();
        assert!(
            sp["input_schema"]["properties"].is_object()
                && sp["input_schema"]["required"].is_array(),
            "{}",
            sp["name"]
        );
    }
    // the lock knows two of these by name
    assert!(
        crate::services::lock::tool_area("ssh_tunnels", &json!({})).is_some()
            && crate::services::lock::tool_area("cinema", &json!({})).is_some()
    );
}
