//! "Remember where I put it": `{item, place, time, optional photo}` by voice, found again with fuzzy matching.
//!
//! "Put my keys in the blue bowl" is stored (with a camera picture when asked); "where are my keys" finds the
//! best match even when the wording differs ("key", "car keys"). Entries for the same item replace the older one.
//! List and delete in the web panel. State: `<data_dir>/state/whereis.json`, pictures in `<data_dir>/whereis/`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub const MAX_PLACES: usize = 200;

const STOP: &[&str] = &[
    "where", "wheres", "are", "is", "my", "the", "a", "an", "did", "i", "put", "left", "leave",
    "of", "on", "in", "to", "for", "when", "does", "end", "ends", "warranty", "was", "were", "me",
    "find", "show", "have", "do", "you", "know", "remember", "please", "it", "that", "this", "at",
    "by", "and", "or", "with", "mi", "el", "la", "los", "las", "donde", "estan", "esta", "meine",
    "mein", "wo", "ist", "sind", "kde", "je", "jsou", "moje", "můj",
];

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty() && !STOP.contains(t))
        .map(str::to_owned)
        .collect()
}

fn stem(t: &str) -> String {
    if let Some(base) = t.strip_suffix("ies").filter(|b| b.len() >= 2) {
        return format!("{base}y");
    }
    if let Some(base) = t
        .strip_suffix("es")
        .filter(|b| b.len() >= 4 && (b.ends_with(['s', 'x', 'z', 'h'])))
    {
        return base.to_owned();
    }
    match t.strip_suffix('s') {
        Some(base) if t.len() > 3 && !t.ends_with("ss") => base.to_owned(),
        _ => t.to_owned(),
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1)
                .min(cur[j - 1] + 1)
                .min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn token_score(q: &str, t: &str) -> f32 {
    if q == t {
        return 1.0;
    }
    let (sq, st) = (stem(q), stem(t));
    if sq == st {
        return 0.95;
    }
    let (short, long) = if sq.len() <= st.len() {
        (&sq, &st)
    } else {
        (&st, &sq)
    };
    if short.chars().count() >= 3 && long.starts_with(short.as_str()) {
        return 0.85;
    }
    let d = edit_distance(&sq, &st);
    let n = sq.chars().count().min(st.chars().count());
    if n >= 5 && d <= 1 {
        0.8
    } else if n >= 8 && d <= 2 {
        0.7
    } else {
        0.0
    }
}

/// How well `query` ("where are my car keys") matches `text` ("keys"), 0.0..=1.0. Pure.
pub fn match_score(query: &str, text: &str) -> f32 {
    let q = tokens(query);
    if q.is_empty() {
        return 0.0;
    }
    let t = tokens(text);
    if t.is_empty() {
        return 0.0;
    }
    q.iter()
        .map(|qt| {
            t.iter()
                .map(|tt| token_score(qt, tt))
                .fold(0.0f32, f32::max)
        })
        .sum::<f32>()
        / q.len() as f32
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub id: u64,
    pub item: String,
    pub place: String,
    /// YYYY-MM-DD HH:MM
    pub time: String,
    /// File name in `whereis/` ("" = no picture).
    #[serde(default)]
    pub photo: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    items: Vec<Place>,
}

pub struct Places {
    state_path: PathBuf,
    photo_dir: PathBuf,
    inner: Mutex<Stored>,
}

fn clean(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

impl Places {
    pub fn new_in(data_dir: &Path) -> Self {
        let state_path = data_dir.join("state").join("whereis.json");
        let stored = std::fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            state_path,
            photo_dir: data_dir.join("whereis"),
            inner: Mutex::new(stored),
        }
    }

    fn persist(&self, s: &Stored) -> Result<()> {
        if let Some(d) = self.state_path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = self.state_path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(s)?)?;
        std::fs::rename(tmp, &self.state_path)?;
        Ok(())
    }

    pub fn list(&self) -> Vec<Place> {
        let mut v = self.inner.lock().unwrap().items.clone();
        v.sort_by(|a, b| b.time.cmp(&a.time).then(b.id.cmp(&a.id)));
        v
    }

    /// Remember `item` at `place`; the same item (by name) replaces its old entry. `jpeg` = optional picture.
    pub fn remember(
        &self,
        item: &str,
        place: &str,
        jpeg: Option<&[u8]>,
        now: chrono::DateTime<chrono::Local>,
    ) -> Result<Place> {
        let (item, place) = (clean(item, 60), clean(place, 120));
        if item.is_empty() || place.is_empty() {
            bail!("I need both the thing and where you put it");
        }
        let mut g = self.inner.lock().unwrap();
        if let Some(pos) = g.items.iter().position(|p| {
            match_score(&item, &p.item) >= 0.95 && match_score(&p.item, &item) >= 0.95
        }) {
            let old = g.items.remove(pos);
            self.park_photo(&old);
        }
        if g.items.len() >= MAX_PLACES {
            let oldest = g
                .items
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.time.cmp(&b.1.time))
                .map(|(i, _)| i);
            if let Some(i) = oldest {
                let old = g.items.remove(i);
                self.park_photo(&old);
            }
        }
        g.next_id = g.next_id.max(1);
        let id = g.next_id;
        g.next_id += 1;
        let photo = match jpeg {
            Some(b) => {
                std::fs::create_dir_all(&self.photo_dir)?;
                let name = format!("place-{id}.jpg");
                std::fs::write(self.photo_dir.join(&name), b)?;
                name
            }
            None => String::new(),
        };
        let p = Place {
            id,
            item,
            place,
            time: now.format("%Y-%m-%d %H:%M").to_string(),
            photo,
        };
        g.items.push(p.clone());
        self.persist(&g)?;
        Ok(p)
    }

    fn park_photo(&self, p: &Place) {
        if !p.photo.is_empty() && self.photo_dir.join(&p.photo).is_file() {
            let old = self.photo_dir.join("replaced");
            if std::fs::create_dir_all(&old).is_ok() {
                let _ = std::fs::rename(self.photo_dir.join(&p.photo), old.join(&p.photo));
            }
        }
    }

    /// The best match for a spoken question.
    pub fn find(&self, query: &str) -> Option<Place> {
        let g = self.inner.lock().unwrap();
        g.items
            .iter()
            .map(|p| (match_score(query, &p.item), p))
            .filter(|(s, _)| *s >= 0.5)
            .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.time.cmp(&b.1.time)))
            .map(|(_, p)| p.clone())
    }

    pub fn forget(&self, id: u64) -> Result<bool> {
        let mut g = self.inner.lock().unwrap();
        let Some(pos) = g.items.iter().position(|p| p.id == id) else {
            return Ok(false);
        };
        let old = g.items.remove(pos);
        self.park_photo(&old);
        self.persist(&g)?;
        Ok(true)
    }

    pub fn photo_path(&self, id: u64) -> Option<PathBuf> {
        let g = self.inner.lock().unwrap();
        let p = g.items.iter().find(|p| p.id == id)?;
        (!p.photo.is_empty())
            .then(|| self.photo_dir.join(&p.photo))
            .filter(|p| p.is_file())
    }
}

/// "Your keys: in the blue bowl (put there yesterday at 18:30)."
pub fn answer_sentence(p: &Place, now: chrono::NaiveDateTime) -> String {
    let when = chrono::NaiveDateTime::parse_from_str(&p.time, "%Y-%m-%d %H:%M")
        .ok()
        .map(|t| {
            let days = (now.date() - t.date()).num_days();
            match days {
                0 => format!("today at {}", t.format("%H:%M")),
                1 => format!("yesterday at {}", t.format("%H:%M")),
                2..=13 => format!("{days} days ago"),
                _ => t.format("on %-d %B").to_string(),
            }
        });
    match when {
        Some(w) => format!("Your {}: {} (you told me {w}).", p.item, p.place),
        None => format!("Your {}: {}.", p.item, p.place),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn fuzzy_matching_handles_plurals_typos_and_extra_words() {
        assert_eq!(match_score("where are my keys", "keys"), 1.0);
        assert!(match_score("where are my keys", "key") >= 0.9);
        assert!(match_score("where are my car keys", "keys") >= 0.5);
        assert!(match_score("keys", "car keys") >= 0.9);
        assert!(match_score("pasport", "passport") >= 0.8);
        assert!(match_score("glasses", "reading glasses") >= 0.9);
        assert!(match_score("charger", "phone charger") >= 0.9);
        assert!(match_score("battery", "batteries") >= 0.9);
        assert_eq!(match_score("keys", "wallet"), 0.0);
        assert_eq!(match_score("where is my", "keys"), 0.0); // only stop words
        assert_eq!(match_score("keys", ""), 0.0);
        assert!(match_score("wallet", "walnut") < 0.5);
        // half the words match: half the score
        let s = match_score("blue umbrella", "umbrella");
        assert!((0.45..=0.55).contains(&s), "{s}");
    }

    #[test]
    fn places_are_stored_replaced_found_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("homepot-whereis-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = Places::new_in(&dir);
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 9, 18, 30, 0)
            .unwrap();
        let keys = svc
            .remember("keys", "in the blue bowl", Some(&[0xFF, 0xD8]), now)
            .unwrap();
        svc.remember("passport", "top drawer of the desk", None, now)
            .unwrap();
        assert!(svc.photo_path(keys.id).is_some());
        assert_eq!(
            svc.find("where are my keys").unwrap().place,
            "in the blue bowl"
        );
        assert_eq!(svc.find("where is my pasport").unwrap().item, "passport");
        assert!(svc.find("where is the submarine").is_none());
        // same item again replaces the old entry (and parks its picture)
        let k2 = svc
            .remember(
                "Keys",
                "on the hook",
                None,
                now + chrono::Duration::minutes(5),
            )
            .unwrap();
        assert_eq!(svc.list().len(), 2);
        assert_eq!(svc.find("keys").unwrap().id, k2.id);
        assert!(dir.join("whereis/replaced/place-1.jpg").is_file());
        assert!(svc.remember("", "x", None, now).is_err());
        assert!(svc.remember("x", "  ", None, now).is_err());
        assert_eq!(Places::new_in(&dir).list().len(), 2);
        assert!(svc.forget(k2.id).unwrap());
        assert!(!svc.forget(k2.id).unwrap());
        assert!(svc.find("keys").is_none());
    }

    #[test]
    fn the_answer_says_when() {
        let p = Place {
            id: 1,
            item: "keys".into(),
            place: "in the blue bowl".into(),
            time: "2026-12-08 18:30".into(),
            photo: String::new(),
        };
        let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 9)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        assert_eq!(
            answer_sentence(&p, now),
            "Your keys: in the blue bowl (you told me yesterday at 18:30)."
        );
    }
}
