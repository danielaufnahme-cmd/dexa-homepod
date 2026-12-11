//! Notification feed: the capped list of alerts shown on the notifications slide.

use super::*;

pub const FEED_MAX: usize = 100;
pub(super) const MAX_TITLE_CHARS: usize = 120;
pub(super) const MAX_TEXT_CHARS: usize = 600;

/// One feed entry. `kind`: reminder | alert | urgent | package | price | matrix | call | pc | watchdog | net | info …
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedItem {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub text: String,
    pub at: DateTime<Local>,
}

pub(super) fn clip_chars(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Lower-case `a-z0-9_-`, at most 16 characters; "" becomes "info".
pub fn normalize_kind(kind: &str) -> String {
    let k: String = kind
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(16)
        .collect();
    if k.is_empty() {
        "info".into()
    } else {
        k
    }
}

/// Newest-first list with a size cap, saved as JSON after every change (when it has a path).
#[derive(Debug, Default)]
pub struct NotificationFeed {
    path: Option<PathBuf>,
    items: Vec<FeedItem>,
    next_id: u64,
}

impl NotificationFeed {
    /// Load `path` (missing or broken file = empty feed).
    pub fn load(path: PathBuf) -> Self {
        let mut items: Vec<FeedItem> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        items.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.cmp(&a.id)));
        items.truncate(FEED_MAX);
        let next_id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        Self {
            path: Some(path),
            items,
            next_id,
        }
    }

    pub fn items(&self) -> &[FeedItem] {
        &self.items
    }

    /// Add an entry on top. Empty title and text = nothing added.
    pub fn push(
        &mut self,
        kind: &str,
        title: &str,
        text: &str,
        at: DateTime<Local>,
    ) -> Option<FeedItem> {
        let (title, text) = (
            clip_chars(title, MAX_TITLE_CHARS),
            clip_chars(text, MAX_TEXT_CHARS),
        );
        if title.is_empty() && text.is_empty() {
            return None;
        }
        let item = FeedItem {
            id: self.next_id,
            kind: normalize_kind(kind),
            title,
            text,
            at,
        };
        self.next_id += 1;
        self.items.insert(0, item.clone());
        self.items.truncate(FEED_MAX);
        self.save();
        Some(item)
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.save();
    }

    /// Remove one entry; false = no such id.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        let removed = self.items.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_json_atomic(path, &self.items) {
            tracing::warn!("notifications: save failed: {e:#}");
        }
    }
}

pub(super) fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Put something in the notification feed from any service (no-op before the services start).
/// Public entry point for other services; nothing in this crate calls it yet.
#[allow(dead_code)]
pub fn push(kind: &str, title: &str, text: &str) {
    if let Some(st) = crate::services::state() {
        st.slides.notify(kind, title, text);
    }
}

/// Feed entry for a parcel whose status changed (None = no change worth a notification).
pub fn package_change(prev: Option<PackageStatus>, item: &PackageItem) -> Option<(String, String)> {
    let prev = prev?;
    if prev == item.status || item.status == PackageStatus::Unknown {
        return None;
    }
    let label = if item.label.trim().is_empty() {
        item.carrier.clone()
    } else {
        item.label.clone()
    };
    let mut text = item.status.text().to_owned();
    if !item.carrier.is_empty() {
        text.push_str(" · ");
        text.push_str(&item.carrier);
    }
    Some((label, text))
}
