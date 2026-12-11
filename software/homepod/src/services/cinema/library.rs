//! Movie and series library: file name parsing, season/episode detection and the next episode.

use super::*;

pub fn is_video(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

pub(super) const TAGS: &[&str] = &[
    "1080p", "720p", "2160p", "480p", "4k", "bluray", "brrip", "web-dl", "webrip", "hdtv", "x264",
    "x265", "h264", "h265", "hevc", "dvdrip", "remux",
];

/// "The.Matrix.1999.1080p.BluRay" -> "The Matrix 1999"; "Some Film (2001)" stays as it is.
pub fn clean_title(stem: &str) -> String {
    let spaced: String = if stem.contains(' ') {
        stem.to_owned()
    } else {
        stem.replace(['.', '_'], " ")
    };
    let mut out: Vec<&str> = Vec::new();
    for w in spaced.split_whitespace() {
        if TAGS.contains(&w.to_ascii_lowercase().as_str()) {
            break;
        }
        out.push(w);
    }
    let t = out.join(" ");
    let t = t.trim_matches(|c: char| c == '-' || c == ' ').to_owned();
    if t.is_empty() {
        stem.to_owned()
    } else {
        t
    }
}

/// (season, episode, byte range of the marker) of `S02E05`, `s2e5` or `2x05` in a file stem.
pub fn find_season_episode(stem: &str) -> Option<(u32, u32, std::ops::Range<usize>)> {
    let b = stem.as_bytes();
    let digits = |from: usize| -> (u32, usize) {
        let mut i = from;
        let mut v: u32 = 0;
        while i < b.len() && b[i].is_ascii_digit() && i - from < 4 {
            v = v * 10 + (b[i] - b'0') as u32;
            i += 1;
        }
        (v, i)
    };
    for i in 0..b.len() {
        let prev_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if !prev_ok {
            continue;
        }
        if (b[i] == b's' || b[i] == b'S') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            let (s, j) = digits(i + 1);
            if j < b.len()
                && (b[j] == b'e' || b[j] == b'E')
                && b.get(j + 1).is_some_and(u8::is_ascii_digit)
            {
                let (e, k) = digits(j + 1);
                if s <= 99 && e <= 999 {
                    return Some((s, e, i..k));
                }
            }
        }
        if b[i].is_ascii_digit() {
            let (s, j) = digits(i);
            if j < b.len()
                && (b[j] == b'x' || b[j] == b'X')
                && b.get(j + 1).is_some_and(u8::is_ascii_digit)
                && j - i <= 2
            {
                let (e, k) = digits(j + 1);
                let next_digit = b.get(k).is_some_and(u8::is_ascii_digit);
                if s <= 99 && e <= 999 && !next_digit && k - (j + 1) <= 3 && k - (j + 1) >= 2 {
                    return Some((s, e, i..k));
                }
            }
        }
    }
    None
}

/// "Season 2", "season02", "S02", "Staffel 3", "Specials" -> season number.
pub fn parse_season_dir(name: &str) -> Option<u32> {
    let l = name.trim().to_lowercase();
    if l == "specials" || l == "special" {
        return Some(0);
    }
    for p in [
        "season",
        "staffel",
        "serie",
        "série",
        "sezona",
        "saison",
        "temporada",
        "s",
    ] {
        if let Some(rest) = l.strip_prefix(p) {
            let rest = rest.trim_start_matches([' ', '_', '.', '-']);
            if !rest.is_empty() && rest.len() <= 3 && rest.bytes().all(|c| c.is_ascii_digit()) {
                return rest.parse().ok();
            }
        }
    }
    None
}

/// An item of the Series folder from its path relative to that folder.
pub fn parse_episode(rel: &Path) -> Option<CinemaItem> {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let file = parts.last()?;
    if !is_video(file) {
        return None;
    }
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    let marker = find_season_episode(&stem);
    let dir_season = parts.iter().rev().skip(1).find_map(|p| parse_season_dir(p));
    let (mut season, mut episode, mut title_part) = match &marker {
        Some((s, e, r)) => (*s, *e, stem[r.end..].to_owned()),
        None => (dir_season.unwrap_or(1), 0, stem.clone()),
    };
    if marker.is_none() {
        // "E05", "Episode 5" or a leading "05 - Title"
        let l = stem.to_lowercase();
        let lead: String = l.chars().take_while(char::is_ascii_digit).collect();
        if let Some(i) = l
            .find("episode ")
            .map(|i| i + 8)
            .or_else(|| l.find(" e").map(|i| i + 2))
        {
            let n: String = l[i..].chars().take_while(char::is_ascii_digit).collect();
            episode = n.parse().unwrap_or(0);
        } else if !lead.is_empty() && lead.len() <= 3 {
            episode = lead.parse().unwrap_or(0);
            title_part = stem[lead.len()..]
                .trim_start_matches([' ', '-', '.', '_'])
                .to_owned();
        }
    } else if let Some(ds) = dir_season {
        season = if season == 0 { ds } else { season };
    }
    let show = if parts.len() >= 2 {
        let first = &parts[0];
        if parse_season_dir(first).is_some() {
            find_show_from_name(&stem)
        } else {
            clean_title(first)
        }
    } else {
        find_show_from_name(&stem)
    };
    let mut title = clean_title(title_part.trim());
    if title.is_empty() || title == show {
        title = if episode > 0 {
            format!("Episode {episode}")
        } else {
            clean_title(&stem)
        };
    }
    Some(CinemaItem {
        id: format!("s:{}", parts.join("/")),
        kind: "episode".into(),
        title,
        show,
        season,
        episode,
        ..Default::default()
    })
}

pub fn find_show_from_name(stem: &str) -> String {
    match find_season_episode(stem) {
        Some((_, _, r)) if r.start > 0 => clean_title(&stem[..r.start]),
        _ => "Unsorted".into(),
    }
}

pub fn parse_movie(rel: &Path) -> Option<CinemaItem> {
    let file = rel.file_name()?.to_string_lossy().into_owned();
    if !is_video(&file) {
        return None;
    }
    let stem = Path::new(&file).file_stem()?.to_string_lossy().into_owned();
    let id: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(CinemaItem {
        id: format!("m:{}", id.join("/")),
        kind: "movie".into(),
        title: clean_title(&stem),
        ..Default::default()
    })
}

/// Video files below `root` (relative paths), bounded in depth and count; symlinked folders are not followed.
pub fn list_videos(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, rel: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > MAX_DEPTH || out.len() >= MAX_FILES {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let rel2 = rel.join(&name);
            if ft.is_dir() {
                walk(&e.path(), &rel2, depth + 1, out);
            } else if (ft.is_file() || ft.is_symlink()) && is_video(&name.to_string_lossy()) {
                out.push(rel2);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, Path::new(""), 0, &mut out);
    out
}

pub fn build_library(movies_root: &Path, series_root: &Path) -> CinemaLibrary {
    let mut movies: Vec<CinemaItem> = list_videos(movies_root)
        .iter()
        .filter_map(|p| parse_movie(p))
        .collect();
    for m in &mut movies {
        m.path = movies_root
            .join(m.id.trim_start_matches("m:"))
            .to_string_lossy()
            .into_owned();
    }
    movies.sort_by_key(|m| m.title.to_lowercase());
    let mut shows: Vec<CinemaShow> = Vec::new();
    for p in list_videos(series_root) {
        let Some(mut item) = parse_episode(&p) else {
            continue;
        };
        item.path = series_root.join(&p).to_string_lossy().into_owned();
        let show = match shows
            .iter_mut()
            .position(|s| s.name.eq_ignore_ascii_case(&item.show))
        {
            Some(i) => &mut shows[i],
            None => {
                shows.push(CinemaShow {
                    name: item.show.clone(),
                    seasons: Vec::new(),
                });
                shows.last_mut().unwrap()
            }
        };
        match show.seasons.iter_mut().find(|s| s.number == item.season) {
            Some(s) => s.episodes.push(item),
            None => show.seasons.push(CinemaSeason {
                number: item.season,
                episodes: vec![item],
            }),
        }
    }
    for s in &mut shows {
        s.seasons.sort_by_key(|x| x.number);
        for se in &mut s.seasons {
            se.episodes.sort_by(|a, b| {
                (a.episode, a.title.to_lowercase()).cmp(&(b.episode, b.title.to_lowercase()))
            });
        }
    }
    shows.sort_by_key(|s| s.name.to_lowercase());
    CinemaLibrary {
        available: false,
        movies_dir: movies_root.to_string_lossy().into(),
        series_dir: series_root.to_string_lossy().into(),
        movies,
        shows,
    }
}

/// The episode after `id` in the same show (next in the season, else the first of the next season).
pub fn next_episode(lib: &CinemaLibrary, id: &str) -> Option<CinemaItem> {
    for show in &lib.shows {
        let flat: Vec<&CinemaItem> = show
            .seasons
            .iter()
            .flat_map(|s| s.episodes.iter())
            .collect();
        if let Some(i) = flat.iter().position(|e| e.id == id) {
            return flat.get(i + 1).map(|e| (*e).clone());
        }
    }
    None
}
