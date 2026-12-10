//! Smart alarm song: "a fresh track each morning". An alarm whose `music_query` is
//! `fresh:library` or `fresh:playlist:<link or "favorites">` picks a song at ring time, never one of the
//! last N picks (kept in `<data_dir>/state/alarm_song.json`). If nothing can be played the alarm tone sounds.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::bus::Track;
use crate::services::ServiceState;

/// How many of the last picks are avoided.
pub const AVOID_LAST: usize = 7;
const KEEP: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Library,
    /// A playlist link, or "favorites".
    Playlist(String),
}

/// `fresh:library`, `fresh:playlist:<x>`; anything else is a normal search query (None).
pub fn parse_spec(query: &str) -> Option<Source> {
    let q = query.trim();
    let rest = q.strip_prefix("fresh:")?;
    if rest.eq_ignore_ascii_case("library") {
        Some(Source::Library)
    } else {
        let p = rest.strip_prefix("playlist:")?.trim();
        (!p.is_empty()).then(|| Source::Playlist(p.to_owned()))
    }
}

pub fn spec_string(source: &Source) -> String {
    match source {
        Source::Library => "fresh:library".into(),
        Source::Playlist(p) => format!("fresh:playlist:{p}"),
    }
}

/// SplitMix64: a tiny seeded generator (the picker is tested with fixed seeds).
pub fn next_rand(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Index of the song to ring with: random among those not in the last `avoid` picks (`recent` is oldest first).
/// With fewer songs than that, the one picked longest ago (or never) wins. None when there are no songs.
pub fn pick(ids: &[String], recent: &[String], avoid: usize, seed: u64) -> Option<usize> {
    if ids.is_empty() {
        return None;
    }
    let tail: &[String] = &recent[recent.len().saturating_sub(avoid)..];
    let fresh: Vec<usize> = (0..ids.len())
        .filter(|&i| !tail.contains(&ids[i]))
        .collect();
    if !fresh.is_empty() {
        let mut s = seed;
        return Some(fresh[(next_rand(&mut s) % fresh.len() as u64) as usize]);
    }
    // Everything was picked lately: take the oldest pick.
    (0..ids.len()).min_by_key(|&i| {
        recent
            .iter()
            .rposition(|r| *r == ids[i])
            .map(|p| p as isize)
            .unwrap_or(-1)
    })
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Recent {
    ids: Vec<String>,
}

fn remember(id: &str) {
    let mut r: Recent = crate::config::load_state("alarm_song");
    r.ids.retain(|x| x != id);
    r.ids.push(id.to_owned());
    let over = r.ids.len().saturating_sub(KEEP);
    r.ids.drain(..over);
    let _ = crate::config::save_state("alarm_song", &r);
}

pub fn recent_ids() -> Vec<String> {
    crate::config::load_state::<Recent>("alarm_song").ids
}

async fn candidates(st: &Arc<ServiceState>, source: &Source) -> Vec<Track> {
    let library = || {
        crate::services::musicsync::global()
            .map(|l| l.search(""))
            .unwrap_or_default()
    };
    match source {
        Source::Library => library(),
        Source::Playlist(p) if p.eq_ignore_ascii_case("favorites") => {
            let f = st.music.favorites();
            if f.is_empty() {
                library()
            } else {
                f
            }
        }
        Source::Playlist(url) => match st.music.playlist_tracks(url).await {
            Ok(t) if !t.is_empty() => t,
            // No internet or an unreadable link: the offline library still has songs.
            _ => library(),
        },
    }
}

/// Ring with music: a fresh pick for `fresh:` queries, a normal search otherwise. Falls back to the alarm tone.
pub async fn play_alarm_music(st: &Arc<ServiceState>, query: &str) {
    let Some(source) = parse_spec(query) else {
        let _ = st.music.play_query(query, false).await;
        return;
    };
    let tracks = candidates(st, &source).await;
    let ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let mut order: Vec<usize> = Vec::new();
    if let Some(i) = pick(&ids, &recent_ids(), AVOID_LAST, seed) {
        order.push(i);
    }
    // If the pick cannot play (offline stream), try the next ones before giving up.
    let rest: Vec<usize> = (0..tracks.len())
        .filter(|i| !order.contains(i))
        .take(3)
        .collect();
    order.extend(rest);
    for i in order {
        match st.music.play_tracks(tracks.clone(), i).await {
            Ok(t) => {
                remember(&t.id);
                return;
            }
            Err(e) => tracing::info!("alarm song: {} would not play: {e:#}", tracks[i].title),
        }
    }
    tracing::info!("alarm song: nothing playable, using the alarm tone");
    let _ = tokio::task::spawn_blocking(crate::voice::tts::play_alarm_tone).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("s{i}")).collect()
    }

    #[test]
    fn spec_parsing() {
        assert_eq!(parse_spec("fresh:library"), Some(Source::Library));
        assert_eq!(
            parse_spec(" fresh:playlist:https://x/y "),
            Some(Source::Playlist("https://x/y".into()))
        );
        assert_eq!(parse_spec("fresh:playlist:"), None);
        assert_eq!(parse_spec("fresh:other"), None);
        assert_eq!(parse_spec("Christmas songs"), None);
        for s in [Source::Library, Source::Playlist("favorites".into())] {
            assert_eq!(parse_spec(&spec_string(&s)), Some(s));
        }
    }

    #[test]
    fn never_repeats_the_last_n_picks() {
        let all = ids(10);
        let mut recent: Vec<String> = Vec::new();
        let mut picks = Vec::new();
        for day in 0..200u64 {
            let i = pick(&all, &recent, 5, day * 7919 + 1).unwrap();
            let id = all[i].clone();
            assert!(
                !recent.iter().rev().take(5).any(|r| *r == id),
                "day {day}: {id} repeated within 5 picks"
            );
            recent.push(id.clone());
            picks.push(id);
        }
        // And it does use the whole library.
        let distinct: std::collections::HashSet<_> = picks.iter().collect();
        assert_eq!(distinct.len(), 10);
    }

    #[test]
    fn seeded_and_deterministic() {
        let all = ids(20);
        assert_eq!(pick(&all, &[], 7, 42), pick(&all, &[], 7, 42));
        let seeds: std::collections::HashSet<_> =
            (0..50u64).filter_map(|s| pick(&all, &[], 7, s)).collect();
        assert!(seeds.len() > 5, "different seeds give different songs");
    }

    #[test]
    fn small_libraries_take_the_oldest_pick() {
        let all = ids(3);
        let recent = vec!["s2".to_owned(), "s0".to_owned(), "s1".to_owned()]; // oldest first
        assert_eq!(pick(&all, &recent, 7, 1), Some(2));
        // A never-picked song beats everything.
        assert_eq!(pick(&ids(4), &recent, 7, 1), Some(3));
        assert_eq!(pick(&[], &recent, 7, 1), None);
        assert_eq!(pick(&ids(1), &["s0".into()], 7, 1), Some(0));
    }
}
