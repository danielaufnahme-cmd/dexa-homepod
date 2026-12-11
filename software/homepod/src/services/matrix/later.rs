//! The `#later` / `#desktop` queue: notes the owner sends to read on the desktop.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaterItem {
    pub id: u64,
    pub time: String,
    pub text: String,
}

pub struct LaterQueue {
    path: PathBuf,
    items: Mutex<Vec<LaterItem>>,
}

impl LaterQueue {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("state").join("later.json");
        let items = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            items: Mutex::new(items),
        }
    }

    pub fn list(&self) -> Vec<LaterItem> {
        self.items.lock().unwrap().clone()
    }

    pub fn add(&self, text: &str) -> Result<LaterItem, String> {
        let text: String = text.trim().chars().take(4000).collect();
        if text.is_empty() {
            return Err("Nothing to save: write the text next to #later".into());
        }
        let mut items = self.items.lock().unwrap();
        if items.len() >= MAX_LATER {
            return Err("The desktop queue is full".into());
        }
        let id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        let item = LaterItem {
            id,
            time: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
            text,
        };
        items.push(item.clone());
        self.save(&items);
        Ok(item)
    }

    pub fn remove(&self, id: u64) -> bool {
        let mut items = self.items.lock().unwrap();
        let before = items.len();
        items.retain(|i| i.id != id);
        let changed = items.len() != before;
        if changed {
            self.save(&items);
        }
        changed
    }

    pub fn clear(&self) -> usize {
        let mut items = self.items.lock().unwrap();
        let n = items.len();
        items.clear();
        self.save(&items);
        n
    }

    fn save(&self, items: &[LaterItem]) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(items) {
            let _ = std::fs::write(&self.path, text);
        }
    }
}

pub(super) static LATER: OnceLock<Arc<LaterQueue>> = OnceLock::new();

pub fn later() -> Option<Arc<LaterQueue>> {
    LATER.get().cloned()
}
