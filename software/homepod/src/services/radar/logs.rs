//! Pet sighting and sleep logs kept on disk as capped JSON lists.

use super::*;

pub const PET_LOG_MAX: usize = 50;
pub const SLEEP_LOG_MAX: usize = 60;
/// The same pet is logged again only after this long.
pub(super) const PET_REPEAT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PetSighting {
    /// "2026-12-09 14:03:11"
    pub time: String,
    /// "dog" | "cat"
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleepEntry {
    /// "2026-12-09"
    pub date: String,
    /// Rough time the person went still, "23:10".
    pub still_from: String,
    pub still_minutes: u32,
    /// The sleep sound that was stopped ("" = none was playing).
    pub sound: String,
}

pub fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> Vec<T> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Add one entry to a JSON list file, keeping only the newest `max` (newest first).
pub fn push_capped<T: Serialize + serde::de::DeserializeOwned>(path: &Path, entry: T, max: usize) {
    let mut list: Vec<T> = read_list(path);
    list.insert(0, entry);
    list.truncate(max);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

pub fn pet_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("pet_log.json")
}

pub fn sleep_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("sleep_log.json")
}

/// "Last night you were still for about 25 minutes from 23:10." for the morning briefing, if the
/// newest sleep entry is from last night or this morning.
pub fn last_sleep_sentence(data_dir: &Path, today: chrono::NaiveDate) -> Option<String> {
    let entry = read_list::<SleepEntry>(&sleep_log_path(data_dir))
        .into_iter()
        .next()?;
    let date = chrono::NaiveDate::parse_from_str(&entry.date, "%Y-%m-%d").ok()?;
    let age = (today - date).num_days();
    (0..=1).contains(&age).then(|| {
        format!(
            "The radar saw you settle down at {} last night.",
            entry.still_from
        )
    })
}
