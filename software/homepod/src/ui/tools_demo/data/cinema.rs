//! Demo movie library and playback.

use super::*;

pub fn cinema_library() -> CinemaLibrary {
    let item = |id: &str, title: &str, pos: f64, dur: f64, watched: bool| CinemaItem {
        id: id.into(),
        kind: "movie".into(),
        title: title.into(),
        path: format!("/media/{id}"),
        position_s: pos,
        duration_s: dur,
        watched,
        ..CinemaItem::default()
    };
    let ep =
        |show: &str, season: u32, episode: u32, title: &str, pos: f64, watched: bool| CinemaItem {
            id: format!("{show}/S{season}E{episode}.mkv"),
            kind: "episode".into(),
            title: title.into(),
            show: show.into(),
            season,
            episode,
            path: String::new(),
            position_s: pos,
            duration_s: 2700.0,
            watched,
        };
    CinemaLibrary {
        available: true,
        movies_dir: "/home/daniel/Videos/Movies".into(),
        series_dir: "/home/daniel/Videos/Series".into(),
        movies: vec![
            item("arrival.mkv", "Arrival (2016)", 2410.0, 6960.0, false),
            item("moon.mkv", "Moon (2009)", 0.0, 5820.0, true),
            item("solaris.mkv", "Solaris (1972)", 0.0, 10260.0, false),
            item("stalker.mkv", "Stalker (1979)", 0.0, 9720.0, false),
        ],
        shows: vec![
            CinemaShow {
                name: "The Expanse".into(),
                seasons: vec![
                    CinemaSeason {
                        number: 1,
                        episodes: vec![
                            ep("The Expanse", 1, 1, "Dulcinea", 0.0, true),
                            ep("The Expanse", 1, 2, "The Big Empty", 0.0, true),
                            ep("The Expanse", 1, 3, "Remember the Cant", 1500.0, false),
                            ep("The Expanse", 1, 4, "CQB", 0.0, false),
                        ],
                    },
                    CinemaSeason {
                        number: 2,
                        episodes: vec![
                            ep("The Expanse", 2, 1, "Safe", 0.0, false),
                            ep("The Expanse", 2, 2, "Doors & Corners", 0.0, false),
                        ],
                    },
                ],
            },
            CinemaShow {
                name: "Slow Horses".into(),
                seasons: vec![CinemaSeason {
                    number: 1,
                    episodes: vec![ep("Slow Horses", 1, 1, "Failure's Contagious", 0.0, false)],
                }],
            },
        ],
    }
}

pub fn playback(state: &str, pos: f64) -> CinemaPlayback {
    let item = cinema_library().movies[0].clone();
    CinemaPlayback {
        state: state.into(),
        item: Some(item),
        position_s: pos,
        duration_s: 6960.0,
        volume: 80.0,
        subtitle_tracks: vec![
            CinemaTrack {
                id: 1,
                title: "English".into(),
                lang: "en".into(),
                selected: true,
            },
            CinemaTrack {
                id: 2,
                title: "Deutsch".into(),
                lang: "de".into(),
                selected: false,
            },
        ],
        audio_tracks: vec![
            CinemaTrack {
                id: 1,
                title: "English 5.1".into(),
                lang: "en".into(),
                selected: true,
            },
            CinemaTrack {
                id: 2,
                title: "Czech".into(),
                lang: "cs".into(),
                selected: false,
            },
        ],
        error: String::new(),
    }
}
