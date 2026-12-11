//! Personal facts memory CRUD persisted in `<data_dir>/memory.json`.
//! Feeds `tools::system_context()` so Claude remembers facts across turns and reboots.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

const MAX_FACTS: usize = 200;
const PROMPT_FACTS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub id: u64,
    pub text: String,
    pub created_at: DateTime<Local>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct MemoryStore {
    next_id: u64,
    facts: Vec<Fact>,
}

pub struct MemoryService {
    path: PathBuf,
    store: Mutex<MemoryStore>,
}

impl MemoryService {
    pub fn new_in(data_dir: PathBuf) -> Self {
        let path = data_dir.join("memory.json");
        let mut store: MemoryStore = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if store.next_id == 0 {
            store.next_id = store.facts.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        }
        Self {
            path,
            store: Mutex::new(store),
        }
    }

    fn persist(&self, store: &MemoryStore) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn add(&self, text: &str) -> Result<Fact> {
        let trimmed = text.trim();
        anyhow::ensure!(!trimmed.is_empty(), "Fact text cannot be empty");
        let mut store = self.store.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let fact = Fact {
            id,
            text: trimmed.to_string(),
            created_at: Local::now(),
        };
        store.facts.push(fact.clone());
        if store.facts.len() > MAX_FACTS {
            let excess = store.facts.len() - MAX_FACTS;
            store.facts.drain(..excess);
        }
        self.persist(&store)?;
        Ok(fact)
    }

    pub fn list(&self) -> Vec<Fact> {
        self.store.lock().unwrap().facts.clone()
    }

    pub fn search(&self, query: &str) -> Vec<Fact> {
        let q = query.trim().to_lowercase();
        let store = self.store.lock().unwrap();
        if q.is_empty() {
            return store.facts.clone();
        }
        store
            .facts
            .iter()
            .filter(|f| f.text.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    pub fn delete(&self, id: u64) -> Result<bool> {
        let mut store = self.store.lock().unwrap();
        let before = store.facts.len();
        store.facts.retain(|f| f.id != id);
        let removed = store.facts.len() != before;
        if removed {
            self.persist(&store)?;
        }
        Ok(removed)
    }

    pub fn format_for_prompt(&self) -> String {
        let store = self.store.lock().unwrap();
        if store.facts.is_empty() {
            return String::new();
        }
        let start = store.facts.len().saturating_sub(PROMPT_FACTS);
        let lines: Vec<String> = store.facts[start..]
            .iter()
            .map(|f| format!("- [{}] {}", f.id, f.text))
            .collect();
        format!("Remembered personal facts:\n{}", lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("homepod-mem-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn crud_and_persistence() {
        let dir = temp_dir("crud");
        let svc = MemoryService::new_in(dir.clone());
        assert!(svc.list().is_empty());

        let f1 = svc.add("Parked on level 3").unwrap();
        let f2 = svc.add("Coffee preference: oat flat white").unwrap();
        assert_eq!(svc.list().len(), 2);
        assert_eq!(svc.search("level 3").len(), 1);
        assert!(svc.format_for_prompt().contains("Parked on level 3"));

        assert!(svc.delete(f1.id).unwrap());
        assert!(!svc.delete(9999).unwrap());
        assert_eq!(svc.list().len(), 1);
        assert_eq!(svc.list()[0].id, f2.id);

        // Reload from disk
        let svc2 = MemoryService::new_in(dir.clone());
        assert_eq!(svc2.list().len(), 1);
        assert_eq!(svc2.list()[0].text, "Coffee preference: oat flat white");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
