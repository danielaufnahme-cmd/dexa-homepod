//! Receipt / document / note scanner (#11).
//!
//! A high-resolution camera frame (or the Peace Sign photo) goes to Claude Sonnet 5.5 Vision,
//! which returns the text and the key fields (title, date, total). Each scan is kept in
//! `<data_dir>/scans/` as three files: the picture (`.jpg`), a readable note (`.md`) and the
//! fields (`.json`). On request the summary and the picture are also sent to Telegram.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Command, Event};
use crate::services::vision::is_safe_file_name;
use crate::services::{telegram, ServiceState};
use crate::voice::{claude, VoiceConfig};

const SCAN_SYSTEM: &str =
    "You read photographed documents (receipts, letters, handwritten notes, labels) \
and return exactly what is on them. Never invent text or numbers that are not visible.";

const SCAN_PROMPT: &str = "Read this document. Answer with ONE JSON object and nothing else:\n\
{\"kind\": \"receipt\" | \"invoice\" | \"letter\" | \"note\" | \"other\",\n \
\"title\": short title (shop or sender or subject),\n \
\"date\": date on the document as YYYY-MM-DD or \"\",\n \
\"total\": final amount as a plain number string or \"\",\n \
\"currency\": currency code or symbol or \"\",\n \
\"summary\": one short spoken sentence saying what this is,\n \
\"text\": the full text as clean Markdown (line items as a table when it is a receipt)}\n\
If nothing is readable, use kind \"other\", an empty text and say so in the summary.";

/// Longest side sent to Claude: enough to read small print, small enough to be quick.
const MAX_SIDE: u32 = 1568;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanRecord {
    /// File stem, e.g. `scan-20261208-141500`.
    pub id: String,
    pub created: String,
    pub kind: String,
    pub title: String,
    pub date: String,
    pub total: String,
    pub currency: String,
    pub summary: String,
    pub text: String,
}

/// Pull the fields out of Claude's answer. Accepts the JSON with or without a code fence around
/// it; an answer that is not JSON at all is kept as the text, so nothing read is lost.
pub fn parse_scan_answer(answer: &str) -> ScanRecord {
    let json = match (answer.find('{'), answer.rfind('}')) {
        (Some(a), Some(b)) if b > a => serde_json::from_str::<Value>(&answer[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = json else {
        return ScanRecord {
            kind: "other".into(),
            title: "Scan".into(),
            summary: "I scanned it, but could not sort the text into fields.".into(),
            text: answer.trim().to_owned(),
            ..Default::default()
        };
    };
    let field = |key: &str| match v.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let mut rec = ScanRecord {
        kind: field("kind"),
        title: field("title"),
        date: field("date"),
        total: field("total"),
        currency: field("currency"),
        summary: field("summary"),
        text: field("text"),
        ..Default::default()
    };
    if rec.kind.is_empty() {
        rec.kind = "other".into();
    }
    if rec.title.is_empty() {
        rec.title = "Scan".into();
    }
    rec
}

pub fn to_markdown(rec: &ScanRecord) -> String {
    let mut md = format!(
        "# {}\n\n- Scanned: {}\n- Kind: {}\n",
        rec.title, rec.created, rec.kind
    );
    if !rec.date.is_empty() {
        md.push_str(&format!("- Date: {}\n", rec.date));
    }
    if !rec.total.is_empty() {
        md.push_str(
            &format!("- Total: {} {}\n", rec.total, rec.currency)
                .trim_end()
                .to_owned(),
        );
        md.push('\n');
    }
    if !rec.summary.is_empty() {
        md.push_str(&format!("\n{}\n", rec.summary));
    }
    md.push_str(&format!("\n---\n\n{}\n", rec.text));
    md
}

/// What Homepot says after a scan.
pub fn spoken_line(rec: &ScanRecord) -> String {
    let mut line = if rec.summary.is_empty() {
        format!("Scanned: {}.", rec.title)
    } else {
        rec.summary.clone()
    };
    if !rec.total.is_empty() && !line.contains(&rec.total) {
        line.push_str(&format!(" Total {} {}.", rec.total, rec.currency));
    }
    line.trim().to_owned()
}

pub fn scans_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("scans")
}

/// Saved scans, newest first.
pub fn list(data_dir: &Path) -> Vec<ScanRecord> {
    let dir = scans_dir(data_dir);
    let mut recs: Vec<ScanRecord> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    recs.sort_by(|a, b| b.id.cmp(&a.id));
    recs
}

/// A file of one scan (`<id>.jpg`, `<id>.md`), only from inside the scans folder.
pub fn file_of(data_dir: &Path, name: &str) -> Option<PathBuf> {
    if !is_safe_file_name(name) {
        return None;
    }
    let path = scans_dir(data_dir).join(name);
    path.is_file().then_some(path)
}

pub fn remove(data_dir: &Path, id: &str) -> bool {
    let mut any = false;
    for ext in ["json", "md", "jpg"] {
        if let Some(path) = file_of(data_dir, &format!("{id}.{ext}")) {
            any |= std::fs::remove_file(path).is_ok();
        }
    }
    any
}

fn save(data_dir: &Path, rec: &ScanRecord, jpeg: &[u8]) -> Result<()> {
    let dir = scans_dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{}.jpg", rec.id)), jpeg)?;
    std::fs::write(dir.join(format!("{}.md", rec.id)), to_markdown(rec))?;
    std::fs::write(
        dir.join(format!("{}.json", rec.id)),
        serde_json::to_string_pretty(rec)?,
    )?;
    Ok(())
}

/// The picture as a JPEG no larger than `MAX_SIDE`.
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

pub async fn forward_to_telegram(st: &ServiceState, id: &str) -> Result<usize> {
    let rec = list(&st.data_dir)
        .into_iter()
        .find(|r| r.id == id)
        .context("No such scan")?;
    let jpeg = tokio::fs::read(scans_dir(&st.data_dir).join(format!("{id}.jpg"))).await?;
    let mut caption = format!("{}\n{}", rec.title, rec.summary);
    if !rec.total.is_empty() {
        caption.push_str(&format!("\nTotal: {} {}", rec.total, rec.currency));
    }
    telegram::send_photo_to_allowed(&st.config, caption.trim(), &jpeg).await
}

/// Scan the photo at `photo` (or a fresh high-resolution camera frame when `None`).
pub async fn scan_document(
    st: &Arc<ServiceState>,
    photo: Option<PathBuf>,
    forward: bool,
) -> Result<ScanRecord> {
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
    let vcfg: VoiceConfig = st.config.section("voice");
    let answer = claude::vision_text(
        &http,
        &st.config,
        &vcfg,
        &jpeg,
        SCAN_SYSTEM,
        SCAN_PROMPT,
        2000,
    )
    .await?;

    let now = chrono::Local::now();
    let mut rec = parse_scan_answer(&answer);
    rec.id = format!("scan-{}", now.format("%Y%m%d-%H%M%S"));
    rec.created = now.format("%Y-%m-%d %H:%M").to_string();
    save(&st.data_dir, &rec, &jpeg)?;

    if forward {
        if let Err(e) = forward_to_telegram(st, &rec.id).await {
            tracing::warn!("scan: Telegram forward failed: {e:#}");
            st.bus
                .emit(Event::Toast("Scan saved, Telegram failed".into()));
        }
    }
    Ok(rec)
}

/// Run a scan in the background and tell the user how it went (screen + voice).
pub fn spawn_scan(st: &Arc<ServiceState>, photo: Option<PathBuf>, forward: bool) {
    let st = st.clone();
    st.bus.emit(Event::Toast("Scanning document…".into()));
    st.rt.clone().spawn(async move {
        match scan_document(&st, photo, forward).await {
            Ok(rec) => {
                st.bus
                    .emit(Event::Toast(format!("Scan saved: {}", rec.title)));
                st.bus.send(Command::Speak(spoken_line(&rec)));
            }
            Err(e) => {
                tracing::warn!("scan failed: {e:#}");
                st.bus.emit(Event::Toast(format!("Scan failed: {e}")));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_parsed_with_or_without_a_code_fence() {
        let fenced = "```json\n{\"kind\":\"receipt\",\"title\":\"Albert\",\"date\":\"2026-12-07\",\"total\":23.5,\
                      \"currency\":\"EUR\",\"summary\":\"A grocery receipt from Albert.\",\"text\":\"| Milk | 1.20 |\"}\n```";
        let rec = parse_scan_answer(fenced);
        assert_eq!(rec.kind, "receipt");
        assert_eq!(rec.title, "Albert");
        assert_eq!(rec.total, "23.5");
        assert_eq!(
            spoken_line(&rec),
            "A grocery receipt from Albert. Total 23.5 EUR."
        );

        let plain = parse_scan_answer("Just some words, no JSON here");
        assert_eq!(plain.kind, "other");
        assert_eq!(plain.text, "Just some words, no JSON here");
        assert_eq!(parse_scan_answer("{\"text\":\"x\"}").title, "Scan");
    }

    #[test]
    fn scans_are_saved_listed_served_and_removed() {
        let dir = std::env::temp_dir().join(format!("homepot-scans-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(list(&dir).is_empty());
        for (id, title) in [
            ("scan-20261208-090000", "Older"),
            ("scan-20261208-100000", "Newer"),
        ] {
            let rec = ScanRecord {
                id: id.into(),
                created: "2026-12-08 10:00".into(),
                kind: "note".into(),
                title: title.into(),
                text: "hello".into(),
                ..Default::default()
            };
            save(&dir, &rec, &[0xFF, 0xD8]).unwrap();
        }
        let all = list(&dir);
        assert_eq!(
            all.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["Newer", "Older"]
        );
        let md =
            std::fs::read_to_string(file_of(&dir, "scan-20261208-100000.md").unwrap()).unwrap();
        assert!(md.starts_with("# Newer\n") && md.contains("hello"));
        assert!(file_of(&dir, "../state/settings.toml").is_none());
        assert!(remove(&dir, "scan-20261208-100000"));
        assert!(!remove(&dir, "scan-20261208-100000"));
        assert_eq!(list(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn large_photos_are_shrunk_for_the_request() {
        let img = image::RgbImage::from_pixel(3280, 2464, image::Rgb([200, 200, 200]));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let jpeg = prepare_jpeg(png.get_ref()).unwrap();
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(back.width(), 1568);
        assert!(prepare_jpeg(b"nope").is_err());
    }
}
