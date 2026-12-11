//! Persisted study data: drill stats and the store of mistakes, words and facts.

use super::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DrillStats {
    pub played: u32,
    pub best: u32,
}

/// Everything the hub keeps between runs (`<data_dir>/study/hub/hub.json`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Store {
    pub mistakes: Vec<Mistake>,
    pub vocab: Vec<Word>,
    pub balance: BalanceTracker,
    pub facts: Vec<Fact>,
    pub drill: DrillStats,
}

impl Store {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(self) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
    /// Save a looked-up word once (same word and language, any letter case = already there).
    pub fn add_word(&mut self, word: &str, lang: &str, meaning: &str, today: &str) -> bool {
        if self
            .vocab
            .iter()
            .any(|w| w.word.eq_ignore_ascii_case(word) && w.lang == lang)
        {
            return false;
        }
        self.vocab.push(Word {
            word: word.into(),
            lang: lang.into(),
            meaning: meaning.chars().take(140).collect(),
            seen: 0,
            added: today.into(),
        });
        true
    }
    pub fn add_facts(&mut self, facts: Vec<Fact>) {
        for f in facts {
            if !self
                .facts
                .iter()
                .any(|x| x.text == f.text && x.date == f.date)
            {
                self.facts.push(f);
            }
        }
        let extra = self.facts.len().saturating_sub(300);
        self.facts.drain(..extra);
    }
}
