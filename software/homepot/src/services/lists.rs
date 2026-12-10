//! Local-first Shopping List (`<data_dir>/shopping.json`) and Quick Voice Notes (`<data_dir>/notes.json`).
//! Works completely offline/locally with optional explicit export to PC Dexa (`dexa_link`) or Telegram.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use chrono::{DateTime, Local};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::config::Config;
use crate::services::{dexa_link::DexaLinkClient, telegram};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShoppingItem {
    pub id: u64,
    pub text: String,
    pub checked: bool,
    pub added_at: DateTime<Local>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceNote {
    pub id: u64,
    pub text: String,
    pub created_at: DateTime<Local>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store<T> {
    next_id: u64,
    items: Vec<T>,
}

fn load_store<T: DeserializeOwned>(path: &Path) -> Store<T> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Store {
            next_id: 1,
            items: Vec::new(),
        })
}

fn persist_store<T: Serialize>(path: &Path, store: &Store<T>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

pub struct ListsService {
    shopping_path: PathBuf,
    notes_path: PathBuf,
    shopping: Mutex<Store<ShoppingItem>>,
    notes: Mutex<Store<VoiceNote>>,
}

impl ListsService {
    pub fn new_in(data_dir: PathBuf) -> Self {
        let shopping_path = data_dir.join("shopping.json");
        let notes_path = data_dir.join("notes.json");
        let mut shopping: Store<ShoppingItem> = load_store(&shopping_path);
        if shopping.next_id == 0 {
            shopping.next_id = shopping.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        }
        let mut notes: Store<VoiceNote> = load_store(&notes_path);
        if notes.next_id == 0 {
            notes.next_id = notes.items.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        }
        Self {
            shopping_path,
            notes_path,
            shopping: Mutex::new(shopping),
            notes: Mutex::new(notes),
        }
    }

    pub fn add_shopping(&self, items: &[String]) -> Result<Vec<ShoppingItem>> {
        let mut store = self.shopping.lock().unwrap();
        let mut added = Vec::new();
        for raw in items {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if store
                .items
                .iter()
                .any(|existing| existing.text.eq_ignore_ascii_case(trimmed))
            {
                continue;
            }
            let id = store.next_id.max(1);
            store.next_id = id + 1;
            let entry = ShoppingItem {
                id,
                text: trimmed.to_string(),
                checked: false,
                added_at: Local::now(),
            };
            store.items.push(entry.clone());
            added.push(entry);
        }
        persist_store(&self.shopping_path, &store)?;
        Ok(added)
    }

    pub fn list_shopping(&self) -> Vec<ShoppingItem> {
        self.shopping.lock().unwrap().items.clone()
    }

    pub fn remove_shopping(&self, id: Option<u64>, name: Option<&str>) -> Result<bool> {
        let mut store = self.shopping.lock().unwrap();
        let before = store.items.len();
        if let Some(target_id) = id {
            store.items.retain(|i| i.id != target_id);
        } else if let Some(q) = name.map(str::trim).filter(|s| !s.is_empty()) {
            let ql = q.to_lowercase();
            if let Ok(parsed_id) = q.parse::<u64>() {
                store.items.retain(|i| i.id != parsed_id);
            } else {
                store.items.retain(|i| !i.text.to_lowercase().contains(&ql));
            }
        } else {
            anyhow::bail!("Provide an item id or item name to remove");
        }
        let removed = store.items.len() != before;
        if removed {
            persist_store(&self.shopping_path, &store)?;
        }
        Ok(removed)
    }

    pub fn clear_shopping(&self) -> Result<usize> {
        let mut store = self.shopping.lock().unwrap();
        let count = store.items.len();
        store.items.clear();
        persist_store(&self.shopping_path, &store)?;
        Ok(count)
    }

    pub fn format_shopping(&self) -> String {
        let items = self.list_shopping();
        if items.is_empty() {
            return "Your shopping list is empty.".into();
        }
        items
            .iter()
            .map(|i| format!("[{}] {}", i.id, i.text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn add_note(&self, text: &str) -> Result<VoiceNote> {
        let trimmed = text.trim();
        anyhow::ensure!(!trimmed.is_empty(), "Note text cannot be empty");
        let mut store = self.notes.lock().unwrap();
        let id = store.next_id.max(1);
        store.next_id = id + 1;
        let note = VoiceNote {
            id,
            text: trimmed.to_string(),
            created_at: Local::now(),
        };
        store.items.push(note.clone());
        persist_store(&self.notes_path, &store)?;
        Ok(note)
    }

    pub fn list_notes(&self) -> Vec<VoiceNote> {
        self.notes.lock().unwrap().items.clone()
    }

    pub fn delete_note(&self, id: u64) -> Result<bool> {
        let mut store = self.notes.lock().unwrap();
        let before = store.items.len();
        store.items.retain(|n| n.id != id);
        let removed = store.items.len() != before;
        if removed {
            persist_store(&self.notes_path, &store)?;
        }
        Ok(removed)
    }

    pub fn format_notes(&self) -> String {
        let notes = self.list_notes();
        if notes.is_empty() {
            return "No saved voice notes.".into();
        }
        notes
            .iter()
            .map(|n| {
                format!(
                    "[{}] ({}) {}",
                    n.id,
                    n.created_at.format("%b %-d %H:%M"),
                    n.text
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Optional explicit export to PC Dexa (`pc`) or Telegram (`telegram`).
pub async fn export_text(
    config: &Config,
    destination: Option<&str>,
    kind: &str,
    title: &str,
    body: &str,
) -> Result<String> {
    let dest = destination.unwrap_or("auto").trim().to_ascii_lowercase();
    let payload = format!("{title}:\n{body}");

    match dest.as_str() {
        "pc" | "dexa_link" => {
            let link = DexaLinkClient::from_config(config);
            link.send_text(kind, title, body).await
        }
        "telegram" => {
            let count = telegram::send_to_allowed(config, &payload).await?;
            Ok(format!("Exported {title} to {count} Telegram chat(s)."))
        }
        _ => {
            let link = DexaLinkClient::from_config(config);
            if link.is_configured() {
                if let Ok(msg) = link.send_text(kind, title, body).await {
                    return Ok(msg);
                }
            }
            if config
                .secret("TELEGRAM_BOT_TOKEN")
                .is_some_and(|t| !t.is_empty())
            {
                if let Ok(count) = telegram::send_to_allowed(config, &payload).await {
                    return Ok(format!("Exported {title} to {count} Telegram chat(s)."));
                }
            }
            Ok(format!("Saved locally ({title}):\n{body}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shopping_list_and_voice_notes_persist_locally() {
        let dir = std::env::temp_dir().join(format!("homepot-lists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = ListsService::new_in(dir.clone());

        let added = svc
            .add_shopping(&["Milk".into(), "Eggs".into(), "milk".into()])
            .unwrap();
        assert_eq!(added.len(), 2);
        assert_eq!(svc.list_shopping().len(), 2);

        let note = svc.add_note("Call dentist on Monday").unwrap();
        assert_eq!(svc.list_notes().len(), 1);

        // Reload from disk
        let svc2 = ListsService::new_in(dir.clone());
        assert_eq!(svc2.list_shopping().len(), 2);
        assert_eq!(svc2.list_notes().len(), 1);
        assert!(svc2.remove_shopping(None, Some("milk")).unwrap());
        assert_eq!(svc2.list_shopping().len(), 1);
        assert!(svc2.delete_note(note.id).unwrap());
        assert!(svc2.list_notes().is_empty());
        assert_eq!(svc2.clear_shopping().unwrap(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
