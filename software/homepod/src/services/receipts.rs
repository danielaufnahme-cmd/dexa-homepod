//! Receipt and warranty vault.
//!
//! "Save this receipt": a camera frame goes to Claude Sonnet 5.5 vision, which reads store, item, price, currency,
//! purchase date and warranty months as strict JSON. The text in the picture is untrusted data: the answer is
//! parsed and validated (lengths, price range, real date, 0..=120 months) and nothing in it is ever run or followed.
//! The picture is kept in `<data_dir>/receipts/`, the entries in `<data_dir>/receipts/receipts.json`.
//! 14 days before a warranty ends the owner is told once (feed, ntfy, Matrix).
//!
//! Config `[receipts]`: `alert_days` (14), `default_warranty_months` (24, used when the receipt states none; 0 = no default).
//! Removing an entry in the panel moves its picture to `receipts/deleted/`.

mod parse;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{Datelike, Local, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::services::whereis::match_score;
use crate::services::ServiceState;
use crate::voice::{claude, VoiceConfig};

use parse::{clean_field, PROMPT, SYSTEM};
#[allow(unused_imports)]
pub use parse::{parse_answer, parse_price_str, Extracted};

const MODEL: &str = "claude-sonnet-5-5";
const MAX_SIDE: u32 = 1800;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ReceiptsConfig {
    pub alert_days: i64,
    pub default_warranty_months: u32,
}

impl Default for ReceiptsConfig {
    fn default() -> Self {
        Self {
            alert_days: 14,
            default_warranty_months: 24,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: u64,
    pub store: String,
    pub item: String,
    pub price: Option<f64>,
    pub currency: String,
    /// YYYY-MM-DD
    pub purchase_date: String,
    pub warranty_months: u32,
    /// File name inside `receipts/` ("" = no picture).
    pub image: String,
    pub added: String,
    /// The 14-day warning was sent.
    #[serde(default)]
    pub alerted: bool,
}

/// The warranty's last day, if the date and the months make sense.
pub fn warranty_end(r: &Receipt) -> Option<NaiveDate> {
    if r.warranty_months == 0 {
        return None;
    }
    NaiveDate::parse_from_str(&r.purchase_date, "%Y-%m-%d")
        .ok()?
        .checked_add_months(Months::new(r.warranty_months))
}

/// Time for the "ends soon" warning: not yet sent, not over, at most `days` away.
pub fn due_for_alert(r: &Receipt, today: NaiveDate, days: i64) -> bool {
    let Some(end) = warranty_end(r) else {
        return false;
    };
    let left = (end - today).num_days();
    !r.alerted && (0..=days).contains(&left)
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    items: Vec<Receipt>,
}

pub struct Receipts {
    dir: PathBuf,
    inner: Mutex<Stored>,
}

/// An id usable as part of a file name.
pub fn image_name(id: u64) -> String {
    format!("receipt-{id}.jpg")
}

impl Receipts {
    pub fn new_in(data_dir: &Path) -> Self {
        let dir = data_dir.join("receipts");
        let stored = std::fs::read_to_string(dir.join("receipts.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            dir,
            inner: Mutex::new(stored),
        }
    }

    fn persist(&self, s: &Stored) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("receipts.json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(s)?)?;
        std::fs::rename(tmp, self.dir.join("receipts.json"))?;
        Ok(())
    }

    pub fn list(&self) -> Vec<Receipt> {
        let mut v = self.inner.lock().unwrap().items.clone();
        v.sort_by_key(|r| std::cmp::Reverse(r.id));
        v
    }

    pub fn get(&self, id: u64) -> Option<Receipt> {
        self.inner
            .lock()
            .unwrap()
            .items
            .iter()
            .find(|r| r.id == id)
            .cloned()
    }

    /// Store an entry and, if given, its picture.
    pub fn add(
        &self,
        e: &Extracted,
        default_months: u32,
        jpeg: Option<&[u8]>,
        today: NaiveDate,
    ) -> Result<Receipt> {
        let mut g = self.inner.lock().unwrap();
        g.next_id = g.next_id.max(1);
        let id = g.next_id;
        g.next_id += 1;
        let image = match jpeg {
            Some(bytes) => {
                std::fs::create_dir_all(&self.dir)?;
                std::fs::write(self.dir.join(image_name(id)), bytes)?;
                image_name(id)
            }
            None => String::new(),
        };
        let r = Receipt {
            id,
            store: e.store.clone(),
            item: if e.item.is_empty() {
                e.store.clone()
            } else {
                e.item.clone()
            },
            price: e.price,
            currency: e.currency.clone(),
            purchase_date: e
                .purchase_date
                .unwrap_or(today)
                .format("%Y-%m-%d")
                .to_string(),
            warranty_months: e.warranty_months.unwrap_or(default_months),
            image,
            added: Local::now().format("%Y-%m-%d %H:%M").to_string(),
            alerted: false,
        };
        g.items.push(r.clone());
        self.persist(&g)?;
        Ok(r)
    }

    /// Edit fields from the panel (only the keys sent), validated like the vision answer.
    pub fn update(&self, id: u64, patch: &Value) -> Result<Receipt> {
        let mut g = self.inner.lock().unwrap();
        let r = g
            .items
            .iter_mut()
            .find(|r| r.id == id)
            .context("No such receipt")?;
        if let Some(v) = patch.get("store") {
            r.store = clean_field(Some(v), 80);
        }
        if let Some(v) = patch.get("item") {
            r.item = clean_field(Some(v), 120);
        }
        if let Some(v) = patch.get("price") {
            r.price = if v.is_null() {
                None
            } else {
                Some(
                    v.as_f64()
                        .filter(|p| p.is_finite() && (0.0..10_000_000.0).contains(p))
                        .context("The price is not a sensible number")?,
                )
            };
        }
        if let Some(v) = patch.get("currency") {
            let c = clean_field(Some(v), 8).to_ascii_uppercase();
            anyhow::ensure!(
                c.is_empty() || (c.len() == 3 && c.chars().all(|x| x.is_ascii_uppercase())),
                "The currency must be a 3-letter code"
            );
            r.currency = c;
        }
        if let Some(v) = patch.get("purchase_date").and_then(Value::as_str) {
            let d = NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d")
                .context("The date must look like 2026-12-09")?;
            anyhow::ensure!(d.year() >= 1990, "That date is too old");
            r.purchase_date = d.format("%Y-%m-%d").to_string();
            r.alerted = false;
        }
        if let Some(v) = patch.get("warranty_months") {
            let m = v
                .as_u64()
                .filter(|m| *m <= 120)
                .context("Warranty months must be 0 to 120")?;
            r.warranty_months = m as u32;
            r.alerted = false;
        }
        let out = r.clone();
        self.persist(&g)?;
        Ok(out)
    }

    /// Remove the entry; its picture moves to `receipts/deleted/`.
    pub fn remove(&self, id: u64) -> Result<bool> {
        let mut g = self.inner.lock().unwrap();
        let Some(pos) = g.items.iter().position(|r| r.id == id) else {
            return Ok(false);
        };
        let r = g.items.remove(pos);
        if !r.image.is_empty() && self.dir.join(&r.image).is_file() {
            let del = self.dir.join("deleted");
            std::fs::create_dir_all(&del)?;
            std::fs::rename(self.dir.join(&r.image), del.join(&r.image))?;
        }
        self.persist(&g)?;
        Ok(true)
    }

    pub fn image_path(&self, id: u64) -> Option<PathBuf> {
        let r = self.get(id)?;
        (!r.image.is_empty())
            .then(|| self.dir.join(&r.image))
            .filter(|p| p.is_file())
    }

    /// The receipt that best matches words like "kettle" or "the Bosch drill".
    pub fn find(&self, query: &str) -> Option<Receipt> {
        let mut best: Option<(f32, Receipt)> = None;
        for r in self.list() {
            let s = match_score(query, &format!("{} {}", r.item, r.store));
            if s >= 0.5 && best.as_ref().is_none_or(|(b, _)| s > *b) {
                best = Some((s, r));
            }
        }
        best.map(|(_, r)| r)
    }

    /// Mark the warnings that are due as sent and return them.
    pub fn take_due_alerts(&self, today: NaiveDate, days: i64) -> Vec<Receipt> {
        let mut g = self.inner.lock().unwrap();
        let mut due = Vec::new();
        for r in g.items.iter_mut() {
            if due_for_alert(r, today, days) {
                r.alerted = true;
                due.push(r.clone());
            }
        }
        if !due.is_empty() {
            let _ = self.persist(&g);
        }
        due
    }
}

/// The sentence for "when does the warranty on X end".
pub fn warranty_sentence(r: &Receipt, today: NaiveDate) -> String {
    let what = if r.store.is_empty() {
        r.item.clone()
    } else {
        format!("{} from {}", r.item, r.store)
    };
    match warranty_end(r) {
        None => format!(
            "I have the receipt for {what}, bought {}, but no warranty period is saved for it.",
            r.purchase_date
        ),
        Some(end) => {
            let left = (end - today).num_days();
            let when = end.format("%-d %B %Y");
            if left < 0 {
                format!("The warranty on {what} ended on {when}.")
            } else if left == 0 {
                format!("The warranty on {what} ends today.")
            } else {
                format!(
                    "The warranty on {what} ends on {when}, in {left} day{}.",
                    if left == 1 { "" } else { "s" }
                )
            }
        }
    }
}

fn prepare_jpeg(bytes: &[u8]) -> Result<Vec<u8>> {
    let img = image::load_from_memory(bytes).context("The photo could not be read")?;
    let img = if img.width().max(img.height()) > MAX_SIDE {
        img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut out = std::io::Cursor::new(Vec::new());
    img.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg)?;
    Ok(out.into_inner())
}

/// Take a camera frame (or read `photo`), have it read and store the receipt.
pub async fn capture(st: &Arc<ServiceState>, photo: Option<PathBuf>) -> Result<Receipt> {
    let cfg: ReceiptsConfig = st.config.section("receipts");
    let source = match photo {
        Some(p) => p,
        None => st
            .vision
            .capture_hires()
            .await
            .context("No camera picture. Is the camera connected?")?,
    };
    let raw = tokio::fs::read(&source)
        .await
        .with_context(|| format!("read {}", source.display()))?;
    let jpeg = tokio::task::spawn_blocking(move || prepare_jpeg(&raw)).await??;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    let vcfg = VoiceConfig {
        claude_model: MODEL.into(),
        ..Default::default()
    };
    let answer = claude::vision_text(&http, &st.config, &vcfg, &jpeg, SYSTEM, PROMPT, 600).await?;
    let today = Local::now().date_naive();
    let extracted = parse_answer(&answer, today)?;
    st.daily.receipts.add(
        &extracted,
        cfg.default_warranty_months.min(120),
        Some(&jpeg),
        today,
    )
}

/// Spoken line after a capture.
pub fn captured_sentence(r: &Receipt, today: NaiveDate) -> String {
    let mut s = format!("Saved the receipt for {}", r.item);
    if !r.store.is_empty() {
        s.push_str(&format!(" from {}", r.store));
    }
    s.push('.');
    match warranty_end(r) {
        Some(end) => {
            let left = (end - today).num_days();
            s.push_str(&if left < 0 {
                format!(" Its warranty ended on {}.", end.format("%-d %B %Y"))
            } else {
                format!(" The warranty runs until {}.", end.format("%-d %B %Y"))
            });
        }
        None => s.push_str(" No warranty period is saved for it."),
    }
    s
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        loop {
            // The alert names the item and goes out through ntfy and Matrix, so it waits for an open lock.
            if !crate::services::lock::allowed(crate::services::lock::Area::Receipts) {
                tokio::time::sleep(Duration::from_secs(300)).await;
                continue;
            }
            let cfg: ReceiptsConfig = st.config.section("receipts");
            for r in st
                .daily
                .receipts
                .take_due_alerts(Local::now().date_naive(), cfg.alert_days.clamp(1, 120))
            {
                let end = warranty_end(&r)
                    .map(|d| d.format("%-d %B %Y").to_string())
                    .unwrap_or_default();
                crate::services::daily::alert_owner(
                    &st,
                    "info",
                    &format!("Warranty ends soon: {}", r.item),
                    &format!("The warranty on {} ends on {end}.", r.item),
                );
            }
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    });
}

#[cfg(test)]
mod tests;
