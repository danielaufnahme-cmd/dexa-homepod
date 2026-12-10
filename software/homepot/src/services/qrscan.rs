//! On-demand QR / barcode scanner (Tools tab).
//!
//! The camera sidecar stays idle until `Command::QrScanStart`. Then one scan request goes to it
//! (`qrscan.request` in the vision folder); the sidecar looks at fresh frames for a few seconds (OpenCV
//! `QRCodeDetector`, plus `pyzbar` for bar codes when installed), writes `qrscan.json` and goes back to sleep.
//!
//! The scanned text is untrusted: it is cleaned, classified by `classify()` and shown with a list of actions; nothing
//! is ever opened, fetched or run until the user taps an action (`Command::QrScanAction { action }`).
//!
//! Events: `QrScanStatus { state, message }` (state: scanning | done | timeout | cancelled | busy) and
//! `QrScanResult { text, kind, actions }`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

use crate::bus::{Command, Event};
use crate::services::lock::{self, Area};
use crate::services::tooltypes::QrAction;
use crate::services::{packages, ServiceState};

const MAX_TEXT: usize = 2000;

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct QrScanConfig {
    /// How long the camera looks for a code.
    pub timeout_s: u64,
}

impl Default for QrScanConfig {
    fn default() -> Self {
        Self { timeout_s: 15 }
    }
}

/// What a scan result is: `url`, `recipe`, `tracking`, `wifi` or `text`.
#[derive(Debug, Clone, PartialEq)]
pub struct Classified {
    pub kind: &'static str,
    pub actions: Vec<QrAction>,
    /// For `tracking`: (carrier, number).
    pub tracking: Option<(String, String)>,
}

fn act(id: &str, label: &str) -> QrAction {
    QrAction {
        id: id.into(),
        label: label.into(),
    }
}

/// Clean what the sidecar wrote: plain text only, bounded. Returns the text, or None when nothing usable.
pub fn clean_scan_text(raw: &str) -> Option<String> {
    let t: String = raw
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(MAX_TEXT)
        .collect();
    let t = t.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

/// The text out of the sidecar's `qrscan.json` (`{"text": "...", "format": "QR_CODE"}`).
pub fn parse_scan_file(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    clean_scan_text(v.get("text")?.as_str()?)
}

const RECIPE_HOSTS: &[&str] = &[
    "allrecipes.com",
    "chefkoch.de",
    "bbcgoodfood.com",
    "seriouseats.com",
    "epicurious.com",
    "foodnetwork.com",
    "cookpad.com",
    "tasty.co",
    "delish.com",
    "simplyrecipes.com",
    "bonappetit.com",
    "jamieoliver.com",
    "kuchynelidlu.cz",
    "recepty.cz",
    "toprecepty.cz",
    "mlsnejsi.cz",
    "kitchenstories.com",
    "marmiton.org",
    "cookieandkate.com",
    "budgetbytes.com",
    "minimalistbaker.com",
    "food.com",
    "eatingwell.com",
    "ah.nl",
    "lecker.de",
    "essen-und-trinken.de",
];
const RECIPE_WORDS: &[&str] = &[
    "recipe", "rezept", "recept", "recette", "receta", "ricetta", "przepis",
];

/// (host fragment, carrier name) of tracking pages.
const CARRIER_HOSTS: &[(&str, &str)] = &[
    ("ups.com", "UPS"),
    ("dhl.", "DHL"),
    ("gls-group", "GLS"),
    ("parcelsapp", "Post"),
    ("17track", "Post"),
    ("cainiao", "AliExpress"),
    ("correos", "Correos"),
    ("fedex.com", "FedEx"),
    ("usps.com", "USPS"),
    ("dpd.", "DPD"),
    ("packeta", "Packeta"),
    ("zasilkovna", "Packeta"),
    ("postnord", "PostNord"),
    ("post.cz", "Post"),
    ("amazon.", "Amazon"),
];

fn host_matches(host: &str, list: &[&str]) -> bool {
    list.iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

fn tracking_from_url(u: &url::Url, host: &str) -> Option<(String, String)> {
    let carrier = CARRIER_HOSTS
        .iter()
        .find(|(frag, _)| host.contains(frag))?
        .1;
    let path = u.path().to_lowercase();
    let tracky = path.contains("track")
        || path.contains("sledovani")
        || u.query_pairs().any(|(k, _)| {
            k.to_lowercase().contains("track") || k.to_lowercase().contains("mailno")
        });
    if !tracky {
        return None;
    }
    let candidate = |s: &str| {
        (6..=40).contains(&s.len())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && s.chars().any(|c| c.is_ascii_digit())
    };
    let from_query = u
        .query_pairs()
        .map(|(_, v)| v.into_owned())
        .find(|v| candidate(v));
    let from_path = u
        .path_segments()
        .and_then(|s| s.filter(|x| candidate(x)).last().map(str::to_owned));
    let number = from_query.or(from_path)?.to_ascii_uppercase();
    Some((carrier.to_owned(), number))
}

/// Decide what a scanned text is and which actions may be offered. Pure; never touches the network.
pub fn classify(text: &str) -> Classified {
    let text = text.trim();
    let copy = act("copy", "Copy Text");
    let lower = text.to_ascii_lowercase();
    if (lower.starts_with("http://") || lower.starts_with("https://"))
        && !text.chars().any(char::is_whitespace)
    {
        if let Ok(u) = url::Url::parse(text) {
            if let Some(host) = u
                .host_str()
                .map(|h| h.to_ascii_lowercase())
                .filter(|h| h.contains('.'))
            {
                let host = host.trim_start_matches("www.").to_owned();
                let tracking = tracking_from_url(&u, &host);
                let recipe = host_matches(&host, RECIPE_HOSTS) || {
                    let p = u.path().to_lowercase();
                    RECIPE_WORDS
                        .iter()
                        .any(|w| p.contains(w) || host.contains(w))
                };
                let mut actions = Vec::new();
                if recipe {
                    actions.push(act("open_recipe", "Open as Recipe"));
                }
                if tracking.is_some() {
                    actions.push(act("add_package", "Add to Package Tracker"));
                }
                actions.push(act("open_pc", "Open on PC"));
                actions.push(act("open_url", "Open URL"));
                actions.push(copy);
                let kind = if recipe {
                    "recipe"
                } else if tracking.is_some() {
                    "tracking"
                } else {
                    "url"
                };
                return Classified {
                    kind,
                    actions,
                    tracking,
                };
            }
        }
    }
    if text.len() <= 200 && !lower.starts_with("wifi:") {
        if let Some((carrier, number)) = packages::find_tracking(text, None) {
            return Classified {
                kind: "tracking",
                actions: vec![act("add_package", "Add to Package Tracker"), copy],
                tracking: Some((carrier, number)),
            };
        }
    }
    if lower.starts_with("wifi:") {
        return Classified {
            kind: "wifi",
            actions: vec![copy],
            tracking: None,
        };
    }
    Classified {
        kind: "text",
        actions: vec![copy],
        tracking: None,
    }
}

// ---------------------------------------------------------------------------------------------------- service

#[derive(Default)]
pub struct QrScanService {
    busy: Mutex<bool>,
    last: Mutex<Option<(String, Classified)>>,
}

impl QrScanService {
    pub fn last_text(&self) -> Option<String> {
        self.last.lock().unwrap().as_ref().map(|(t, _)| t.clone())
    }

    pub fn emit_state(&self, st: &ServiceState) {
        if let Some((text, c)) = self.last.lock().unwrap().as_ref() {
            st.bus.emit(Event::QrScanResult {
                text: text.clone(),
                kind: c.kind.into(),
                actions: c.actions.clone(),
            });
        }
    }

    fn set_result(&self, text: String) -> (String, Classified) {
        let c = classify(&text);
        *self.last.lock().unwrap() = Some((text.clone(), c.clone()));
        (text, c)
    }
}

fn vision_dir(st: &ServiceState) -> PathBuf {
    st.vision
        .live_frame_path()
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| st.data_dir.join("vision"))
}

fn status(st: &ServiceState, state: &str, message: &str) {
    st.bus.emit(Event::QrScanStatus {
        state: state.into(),
        message: message.into(),
    });
}

/// Ask the camera for one scan; answers with `QrScanStatus` and finally `QrScanResult`.
pub fn start(st: &Arc<ServiceState>) {
    {
        let mut busy = st.tools.qr.busy.lock().unwrap();
        if *busy {
            status(st, "busy", "A scan is already running");
            return;
        }
        *busy = true;
    }
    let st = st.clone();
    st.rt.clone().spawn(async move {
        let cfg: QrScanConfig = st.config.section("qrscan");
        let dir = vision_dir(&st);
        let result_path = dir.join("qrscan.json");
        let _ = std::fs::remove_file(&result_path);
        status(&st, "scanning", "Hold a code in front of the camera");
        st.bus.emit(Event::WakeScreen);
        let asked = std::time::SystemTime::now();
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(cfg.timeout_s.clamp(3, 60));
        let mut found = None;
        let mut renew = 0u32;
        while tokio::time::Instant::now() < deadline {
            if renew % 10 == 0 {
                st.vision.request("qrscan"); // the request only counts while its file is fresh
            }
            renew += 1;
            tokio::time::sleep(Duration::from_millis(250)).await;
            if !*st.tools.qr.busy.lock().unwrap() {
                break; // cancelled
            }
            let fresh = std::fs::metadata(&result_path)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t >= asked);
            if fresh {
                found = std::fs::read_to_string(&result_path)
                    .ok()
                    .and_then(|s| parse_scan_file(&s));
                if found.is_some() {
                    break;
                }
            }
        }
        let _ = std::fs::remove_file(dir.join("qrscan.request"));
        let was_busy = std::mem::replace(&mut *st.tools.qr.busy.lock().unwrap(), false);
        match found {
            Some(text) => {
                let (text, c) = st.tools.qr.set_result(text);
                status(&st, "done", "");
                st.bus.emit(Event::QrScanResult {
                    text,
                    kind: c.kind.into(),
                    actions: c.actions,
                });
            }
            None if !was_busy => status(&st, "cancelled", ""),
            None => status(&st, "timeout", "No code found. Is the camera running?"),
        }
    });
}

pub fn cancel(st: &ServiceState) {
    let was = std::mem::replace(&mut *st.tools.qr.busy.lock().unwrap(), false);
    if was {
        let _ = std::fs::remove_file(vision_dir(st).join("qrscan.request"));
    }
}

/// The user tapped an action under the last result.
pub fn run_action(st: &Arc<ServiceState>, action: &str) {
    let Some((text, c)) = st.tools.qr.last.lock().unwrap().clone() else {
        st.bus.emit(Event::Toast("Scan something first".into()));
        return;
    };
    if !c.actions.iter().any(|a| a.id == action) {
        st.bus.emit(Event::Toast(
            "That action is not available for this code".into(),
        ));
        return;
    }
    let toast = |m: String| st.bus.emit(Event::Toast(m));
    match action {
        "copy" => match st.daily.drops.add("scan", &text) {
            Ok(_) => toast("Copied to the drop list".into()),
            Err(e) => toast(format!("Copy failed: {e}")),
        },
        "open_url" => match st.daily.drops.add("url", &text) {
            Ok(_) => toast("Showing the link as a QR code for your phone".into()),
            Err(e) => toast(format!("Failed: {e}")),
        },
        "open_pc" => match crate::services::link::hub().map(|h| h.send_open_url(&text)) {
            Some(Ok(())) => toast("Link sent to the PC".into()),
            Some(Err(e)) => toast(e),
            None => toast("PC link is off".into()),
        },
        "add_package" => match c.tracking {
            Some((carrier, number)) => {
                match st
                    .packages
                    .upsert(&carrier, &number, "Scanned code", None, "qr")
                {
                    Ok((item, new)) => toast(if new {
                        format!("Tracking {}", item.tracking)
                    } else {
                        "Already tracked".into()
                    }),
                    Err(e) => toast(format!("Package: {e}")),
                }
            }
            None => toast("No tracking number found".into()),
        },
        "open_recipe" => {
            let st2 = st.clone();
            st.rt.spawn(async move {
                match st2.recipe.fetch_and_open(&text).await {
                    Ok(r) => st2.bus.emit(Event::Toast(format!("Recipe: {}", r.title))),
                    Err(e) => st2.bus.emit(Event::Toast(format!("Recipe failed: {e}"))),
                }
            });
        }
        _ => {}
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::QrScanStart | Command::QrScanAction { .. })
                    if !lock::allowed(Area::QrScan) =>
                {
                    st.bus
                        .emit(Event::Toast("Locked: use Face ID or your PIN".into()));
                }
                Ok(Command::QrScanStart) => start(&st),
                Ok(Command::QrScanCancel) => cancel(&st),
                Ok(Command::QrScanAction { action }) => run_action(&st, &action),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(c: &Classified) -> Vec<&str> {
        c.actions.iter().map(|a| a.id.as_str()).collect()
    }

    #[test]
    fn recipe_urls_offer_open_as_recipe_first() {
        let c = classify("https://www.chefkoch.de/rezepte/123/Pfannkuchen.html");
        assert_eq!(c.kind, "recipe");
        assert_eq!(ids(&c), ["open_recipe", "open_pc", "open_url", "copy"]);
        assert_eq!(
            classify("https://example.com/best-pasta-recipe/").kind,
            "recipe"
        );
        assert_eq!(classify("https://example.com/blog").kind, "url");
        assert_eq!(
            ids(&classify("https://example.com/blog")),
            ["open_pc", "open_url", "copy"]
        );
    }

    #[test]
    fn tracking_numbers_and_carrier_urls() {
        let c = classify("1Z999AA10123456784");
        assert_eq!(c.kind, "tracking");
        assert_eq!(
            c.tracking,
            Some(("UPS".into(), "1Z999AA10123456784".into()))
        );
        assert_eq!(ids(&c), ["add_package", "copy"]);
        let u = classify("https://www.ups.com/track?tracknum=1Z999AA10123456784");
        assert_eq!(u.kind, "tracking");
        assert_eq!(
            u.tracking,
            Some(("UPS".into(), "1Z999AA10123456784".into()))
        );
        assert_eq!(ids(&u), ["add_package", "open_pc", "open_url", "copy"]);
        let g = classify("https://gls-group.com/track/12345678901");
        assert_eq!(g.tracking, Some(("GLS".into(), "12345678901".into())));
        // a carrier home page is not a tracking number
        assert_eq!(classify("https://www.ups.com/").kind, "url");
    }

    #[test]
    fn everything_else_can_only_be_copied() {
        for t in [
            "hello world",
            "WIFI:S:Home;T:WPA;P:secret;;",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://x.org/a",
            "http://",
            "https://nodots/x",
            "https://a.com/x y",
        ] {
            let c = classify(t);
            assert!(
                !ids(&c).contains(&"open_url") && !ids(&c).contains(&"open_recipe"),
                "{t}"
            );
            assert!(ids(&c).contains(&"copy"));
        }
        assert_eq!(classify("WIFI:S:Home;T:WPA;P:secret;;").kind, "wifi");
    }

    #[test]
    fn scan_file_is_cleaned_and_bounded() {
        assert_eq!(
            parse_scan_file(r#"{"text":" hi\u0000there\n ","format":"QR_CODE"}"#),
            Some("hithere".into())
        );
        assert_eq!(parse_scan_file(r#"{"text":"   "}"#), None);
        assert_eq!(parse_scan_file("not json"), None);
        assert_eq!(parse_scan_file(r#"{"text":5}"#), None);
        assert_eq!(
            parse_scan_file(&format!(r#"{{"text":"{}"}}"#, "a".repeat(5000)))
                .unwrap()
                .len(),
            MAX_TEXT
        );
        assert_eq!(clean_scan_text("a\u{1b}[31mb"), Some("a[31mb".into()));
    }
}
