//! #U2 Package & delivery tracker.
//!
//! Parcels come from shipping emails (scanned every few minutes through `services/email.rs`) or are
//! added by hand (voice tool, Web Panel). They are kept in `<data_dir>/state/packages.json`.
//!
//! Status changes come from later emails about the same tracking number and, where a carrier has a
//! public JSON tracking answer, from polling it. Amazon and UPS block scraping, and DHL needs a
//! `DHL_API_KEY` secret: without live tracking a parcel simply keeps its last known status.
//!
//! Everything read from an email is data only: it is searched for numbers and keywords, never run.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Command, Event, PackageItem, PackageStatus};
use crate::services::{email, ServiceState};

const EMAIL_SCAN_EVERY: Duration = Duration::from_secs(10 * 60);
const POLL_EVERY: Duration = Duration::from_secs(30 * 60);
/// Delivered parcels stay listed this long.
const KEEP_DELIVERED_DAYS: i64 = 30;
const MAX_SEEN_UIDS: usize = 500;
const MAX_LABEL_CHARS: usize = 48;

/// What a shipping email says about one parcel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub carrier: String,
    pub tracking: String,
    pub label: String,
    pub status: PackageStatus,
}

// ------------------------------------------------------------------ text parsing

fn has_word(lower: &str, word: &str) -> bool {
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|t| t == word)
}

/// The carrier or shop named in a piece of (lower-case) text.
pub fn carrier_hint(lower: &str) -> Option<&'static str> {
    if lower.contains("aliexpress") || lower.contains("cainiao") {
        Some("AliExpress")
    } else if lower.contains("nkon") {
        Some("NKON")
    } else if lower.contains("amazon") {
        Some("Amazon")
    } else if lower.contains("correos") {
        Some("Correos")
    } else if lower.contains("dhl") {
        Some("DHL")
    } else if has_word(lower, "ups") || lower.contains("united parcel") {
        Some("UPS")
    } else if has_word(lower, "gls") {
        Some("GLS")
    } else {
        None
    }
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn all_alnum(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A token whose shape alone says it is a tracking number. `Some("")` = a postal (S10) number of
/// a country we have no carrier name for.
pub fn carrier_of_number(token: &str) -> Option<&'static str> {
    let t = token;
    if !t.is_ascii() {
        return None;
    }
    let n = t.len();
    if n == 18 && t.starts_with("1Z") && all_alnum(t) {
        return Some("UPS");
    }
    if n == 15 && t.starts_with("TBA") && all_digits(&t[3..]) {
        return Some("Amazon");
    }
    if n == 16 && t.starts_with("LP") && all_digits(&t[2..]) {
        return Some("AliExpress");
    }
    if n == 23 && t.starts_with("PQ") && all_alnum(t) {
        return Some("Correos");
    }
    if (n >= 15 && t.starts_with("JJD") && all_digits(&t[3..]))
        || (n >= 12 && t.starts_with("JVGL") && all_digits(&t[4..]))
    {
        return Some("DHL");
    }
    // UPU S10: two letters, nine digits, two-letter country.
    if n == 13
        && t[..2].bytes().all(|b| b.is_ascii_uppercase())
        && all_digits(&t[2..11])
        && t[11..].bytes().all(|b| b.is_ascii_uppercase())
    {
        return Some(match &t[11..] {
            "CN" => "AliExpress",
            "ES" => "Correos",
            "DE" => "DHL",
            _ => "",
        });
    }
    None
}

const NUMBER_KEYWORDS: &[&str] = &[
    "tracking number",
    "tracking no",
    "tracking id",
    "tracking code",
    "tracking:",
    "track your",
    "sendungsnummer",
    "sendungsverfolgung",
    "paketnummer",
    "número de seguimiento",
    "numero de seguimiento",
    "número de envío",
    "numero de envio",
    "código de envío",
    "codigo de envio",
    "číslo zásilky",
    "cislo zasilky",
    "sledování zásilky",
    "parcel number",
    "shipment number",
    "waybill",
    "awb",
];

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
}

/// A number written right after "tracking number" and its friends.
fn number_after_keyword(lower: &str) -> Option<String> {
    for kw in NUMBER_KEYWORDS {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(kw) {
            let start = from + pos + kw.len();
            let tail: String = lower[start..].chars().take(80).collect();
            for tok in tokens(&tail).take(6) {
                let digits = tok.bytes().filter(u8::is_ascii_digit).count();
                if (8..=30).contains(&tok.len()) && digits >= 6 {
                    return Some(tok.to_ascii_uppercase());
                }
            }
            from = start;
        }
    }
    None
}

/// Amazon order number `123-1234567-1234567` (used when the email has no TBA tracking number).
fn amazon_order(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let shape = [3usize, 7, 7];
    let mut i = 0;
    'outer: while i + 19 <= b.len() {
        if i > 0 && b[i - 1].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let mut j = i;
        for (k, len) in shape.iter().enumerate() {
            if j + len > b.len() || !b[j..j + len].iter().all(u8::is_ascii_digit) {
                i += 1;
                continue 'outer;
            }
            j += len;
            if k < 2 {
                if b.get(j) != Some(&b'-') {
                    i += 1;
                    continue 'outer;
                }
                j += 1;
            }
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            i += 1;
            continue;
        }
        return Some(text[i..j].to_owned());
    }
    None
}

/// Carrier and tracking number in a text. `hint` = carrier named by the sender or the subject.
pub fn find_tracking(text: &str, hint: Option<&'static str>) -> Option<(String, String)> {
    // 1. Numbers that can only be tracking numbers.
    for tok in tokens(text) {
        let up = tok.to_ascii_uppercase();
        // Lower-case words never count: "1Zabc…" style numbers are printed in capitals.
        if up != tok && !tok.starts_with("1z") {
            continue;
        }
        if let Some(carrier) = carrier_of_number(&up) {
            let carrier = hint
                .or((!carrier.is_empty()).then_some(carrier))
                .unwrap_or("Post");
            return Some((carrier.to_owned(), up));
        }
    }
    let lower = text.to_lowercase();
    let carrier = hint.or_else(|| carrier_hint(&lower));
    // 2. "Tracking number: …"
    if let Some(number) = number_after_keyword(&lower) {
        return Some((carrier.unwrap_or("Post").to_owned(), number));
    }
    // 3. Carriers with plain digit numbers, only when the carrier is known.
    match carrier {
        Some(c @ ("DHL" | "GLS")) => {
            let lens: &[usize] = if c == "DHL" { &[10, 12, 20] } else { &[11, 12] };
            tokens(text)
                .find(|t| all_digits(t) && lens.contains(&t.len()))
                .map(|t| (c.to_owned(), t.to_owned()))
        }
        Some("Amazon") => amazon_order(text).map(|n| ("Amazon".to_owned(), n)),
        _ => None,
    }
}

/// The parcel status a (lower-case) text describes, if any.
pub fn status_from_text(lower: &str) -> Option<PackageStatus> {
    let any = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if any(&[
        "delivery attempt failed",
        "could not be delivered",
        "failed delivery",
        "held at customs",
        "returned to sender",
        "zustellung nicht möglich",
        "nicht zugestellt",
        "no se ha podido entregar",
        "nepodařilo doručit",
    ]) {
        return Some(PackageStatus::Exception);
    }
    if any(&[
        "out for delivery",
        "with the courier",
        "arriving today",
        "delivery today",
        "in zustellung",
        "wird heute zugestellt",
        "en reparto",
        "doručujeme dnes",
        "bude dnes doručen",
    ]) {
        return Some(PackageStatus::OutForDelivery);
    }
    if lower.trim_start().starts_with("delivered")
        || any(&[
            "has been delivered",
            "was delivered",
            "were delivered",
            "delivered to your",
            "delivered to the",
            "delivered at",
            "delivered:",
            "status: delivered",
            "zugestellt",
            "entregado",
            "doručeno",
            "doručena",
        ])
    {
        return Some(PackageStatus::Delivered);
    }
    if any(&[
        "in transit",
        "on its way",
        "on the way",
        "arrived at",
        "departed",
        "customs clearance",
        "unterwegs",
        "en tránsito",
        "en transito",
        "en camino",
        "na cestě",
    ]) {
        return Some(PackageStatus::InTransit);
    }
    if any(&[
        "shipped",
        "dispatched",
        "has been sent",
        "handed over to",
        "shipment information received",
        "label created",
        "versandt",
        "versendet",
        "enviado",
        "odeslán",
        "odeslan",
    ]) {
        return Some(PackageStatus::Shipped);
    }
    if any(&[
        "order confirmed",
        "order confirmation",
        "bestellbestätigung",
        "pedido confirmado",
        "objednávka přijata",
    ]) {
        return Some(PackageStatus::Ordered);
    }
    None
}

fn rank(s: PackageStatus) -> u8 {
    match s {
        PackageStatus::Unknown => 0,
        PackageStatus::Ordered => 1,
        PackageStatus::Shipped => 2,
        PackageStatus::InTransit | PackageStatus::Exception => 3,
        PackageStatus::OutForDelivery => 4,
        PackageStatus::Delivered => 5,
    }
}

/// A parcel only moves forward; a problem can show up any time before delivery.
pub fn should_advance(old: PackageStatus, new: PackageStatus) -> bool {
    if old == new || old == PackageStatus::Delivered {
        return false;
    }
    new == PackageStatus::Exception
        || rank(new) > rank(old)
        || (old == PackageStatus::Exception && rank(new) >= 3)
}

fn clip_label(s: &str) -> String {
    let s = s
        .trim()
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '“' | '”' | '\'' | ':' | '-' | '–' | '—' | ',' | '.'
            )
        })
        .trim();
    s.chars()
        .take(MAX_LABEL_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Cut `s` where the item name ends (next field, sentence end).
fn label_until_stop(s: &str) -> &str {
    let lower = s.to_lowercase();
    let mut end = s.len().min(lower.len());
    for stop in [
        ". ",
        "; ",
        " | ",
        " tracking",
        " order ",
        " order:",
        " qty",
        " quantity",
        " carrier",
        " status",
        " sendungsnummer",
        " bestell",
        " menge",
        " número",
        " numero",
        " pedido",
        " estimated",
        " delivery",
        " x1 ",
        " is on ",
        " has been ",
        " was ",
        " will ",
    ] {
        if let Some(p) = lower.find(stop) {
            end = end.min(p);
        }
    }
    if s.is_char_boundary(end) {
        &s[..end]
    } else {
        s
    }
}

/// What is in the parcel: an "Item:" line, something quoted in the subject, or the subject itself.
pub fn extract_label(subject: &str, body: &str) -> String {
    let lower = body.to_lowercase();
    if lower.len() == body.len() {
        for key in [
            "item:",
            "items:",
            "product:",
            "article:",
            "artikel:",
            "producto:",
            "artículo:",
            "položka:",
            "zboží:",
        ] {
            if let Some(p) = lower.find(key) {
                let label = clip_label(label_until_stop(&body[p + key.len()..]));
                if label.chars().count() >= 2 {
                    return label;
                }
            }
        }
    }
    for (open, close) in [('"', '"'), ('“', '”'), ('\'', '\'')] {
        if let Some(a) = subject.find(open) {
            let rest = &subject[a + open.len_utf8()..];
            if let Some(b) = rest.find(close) {
                let label = clip_label(&rest[..b]);
                if label.chars().count() >= 2 {
                    return label;
                }
            }
        }
    }
    let sub_lower = subject.to_lowercase();
    if sub_lower.len() == subject.len() {
        for key in [
            "your order of ",
            "your package with ",
            "shipped: ",
            "delivered: ",
            "dispatched: ",
        ] {
            if let Some(p) = sub_lower.find(key) {
                let label = clip_label(label_until_stop(&subject[p + key.len()..]));
                if label.chars().count() >= 2 {
                    return label;
                }
            }
        }
    }
    let label = clip_label(subject);
    if label.is_empty() {
        "Parcel".into()
    } else {
        label
    }
}

/// Worth downloading the body for? (The sender or the subject talks about a shipment.)
pub fn looks_like_shipping(from: &str, subject: &str) -> bool {
    let from = from.to_lowercase();
    let subject = subject.to_lowercase();
    carrier_hint(&from).is_some()
        || carrier_hint(&subject).is_some()
        || [
            "shipped",
            "shipment",
            "on its way",
            "on the way",
            "dispatched",
            "delivery",
            "delivered",
            "tracking",
            "package",
            "parcel",
            "your order",
            "versandt",
            "versendet",
            "zugestellt",
            "sendung",
            "paket",
            "lieferung",
            "enviado",
            "envío",
            "envio",
            "entrega",
            "pedido",
            "paquete",
            "zásilk",
            "zasilk",
            "balík",
            "balik",
            "doruč",
            "odeslán",
        ]
        .iter()
        .any(|w| subject.contains(w))
}

/// Read one shipping email. None = no tracking number in it.
pub fn parse_shipping_email(from: &str, subject: &str, body: &str) -> Option<Extracted> {
    let hint = carrier_hint(&from.to_lowercase()).or_else(|| carrier_hint(&subject.to_lowercase()));
    let text = format!("{subject}\n{body}");
    let (carrier, tracking) = find_tracking(&text, hint)?;
    let status = status_from_text(&subject.to_lowercase())
        .or_else(|| status_from_text(&body.to_lowercase()))
        .unwrap_or(PackageStatus::Shipped);
    Some(Extracted {
        carrier,
        tracking,
        label: extract_label(subject, body),
        status,
    })
}

/// "Raspberry Pi 5 — Out for Delivery Today": the one line for the badge. "" = nothing to show.
pub fn headline(items: &[PackageItem]) -> String {
    let urgency = |i: &PackageItem| match i.status {
        PackageStatus::OutForDelivery => 0,
        PackageStatus::Exception => 1,
        PackageStatus::Delivered => 5,
        PackageStatus::InTransit => 2,
        PackageStatus::Shipped => 3,
        _ => 4,
    };
    let recent = Local::now() - chrono::Duration::hours(24);
    items
        .iter()
        .filter(|i| i.status != PackageStatus::Delivered || i.updated > recent)
        .min_by_key(|i| urgency(i))
        .map(|i| format!("{} — {}", i.label, i.status.text()))
        .unwrap_or_default()
}

/// The carrier's public tracking page (for the Web Panel link).
pub fn track_url(item: &PackageItem) -> String {
    let t = &item.tracking;
    let by_number = carrier_of_number(t).filter(|c| !c.is_empty());
    match by_number.unwrap_or(item.carrier.as_str()) {
        "UPS" => format!("https://www.ups.com/track?tracknum={t}"),
        "DHL" => format!("https://www.dhl.com/global-en/home/tracking.html?tracking-id={t}"),
        "Correos" => {
            format!("https://www.correos.es/es/en/tools/tracker/items/details?tracking-number={t}")
        }
        "GLS" => format!("https://gls-group.com/track/{t}"),
        "AliExpress" => format!("https://global.cainiao.com/newDetail.htm?mailNoList={t}"),
        "Amazon" => String::new(),
        _ => format!("https://parcelsapp.com/en/tracking/{t}"),
    }
}

/// JSON tracking address we can ask without a browser. None = this carrier cannot be polled.
fn poll_endpoint(item: &PackageItem, dhl_key: bool) -> Option<String> {
    let t = &item.tracking;
    if !all_alnum(t) {
        return None;
    }
    let by_number = carrier_of_number(t).filter(|c| !c.is_empty());
    match by_number.unwrap_or(item.carrier.as_str()) {
        "AliExpress" => Some(format!("https://global.cainiao.com/global/detail.json?mailNos={t}&lang=en-US")),
        "GLS" => Some(format!("https://gls-group.com/app/service/open/rest/EU/en/rstt001?match={t}")),
        "Correos" => Some(format!("https://api1.correos.es/digital-services/searchengines/api/v1/?text={t}&language=EN&searchType=envio")),
        "DHL" if dhl_key => Some(format!("https://api-eu.dhl.com/track/shipments?trackingNumber={t}")),
        _ => None,
    }
}

/// The furthest status named in a carrier's JSON answer (only fields that describe a status).
pub fn status_from_tracking_json(v: &Value) -> Option<PackageStatus> {
    fn walk(v: &Value, key: &str, best: &mut Option<PackageStatus>) {
        match v {
            Value::Object(map) => map.iter().for_each(|(k, v)| walk(v, k, best)),
            Value::Array(items) => items.iter().for_each(|v| walk(v, key, best)),
            Value::String(s) => {
                let key = key.to_lowercase();
                if !(key.contains("status") || key.contains("desc") || key.contains("event")) {
                    return;
                }
                if let Some(found) = status_from_text(&s.to_lowercase()) {
                    if best.map_or(true, |b| rank(found) > rank(b)) {
                        *best = Some(found);
                    }
                }
            }
            _ => {}
        }
    }
    let mut best = None;
    walk(v, "", &mut best);
    best
}

// ------------------------------------------------------------------ service

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    next_id: u64,
    items: Vec<PackageItem>,
    /// Email UIDs already looked at.
    #[serde(default)]
    seen_uids: Vec<u64>,
}

pub struct PackageService {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<Store>,
    /// Night mode: status changes still show on screen but are not spoken.
    quiet: AtomicBool,
}

fn normalize_tracking(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase()
}

impl PackageService {
    pub fn new_in(bus: Bus, data_dir: &std::path::Path) -> Self {
        let path = data_dir.join("state").join("packages.json");
        let mut store: Store = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        store.next_id = store
            .next_id
            .max(store.items.iter().map(|i| i.id).max().unwrap_or(0) + 1);
        Self {
            bus,
            path,
            inner: Mutex::new(store),
            quiet: AtomicBool::new(false),
        }
    }

    fn persist(&self, store: &Store) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn set_quiet(&self, quiet: bool) {
        self.quiet.store(quiet, Ordering::Relaxed);
    }

    /// Active parcels first (most urgent on top), then delivered ones, newest first.
    pub fn list(&self) -> Vec<PackageItem> {
        let mut items = self.inner.lock().unwrap().items.clone();
        items.sort_by(|a, b| {
            let done = |i: &PackageItem| i.status == PackageStatus::Delivered;
            done(a)
                .cmp(&done(b))
                .then(rank(b.status).cmp(&rank(a.status)))
                .then(b.updated.cmp(&a.updated))
        });
        items
    }

    /// Tell the screen the parcel list. While the privacy lock is closed the list is empty, like the tunnels list.
    pub fn emit(&self) {
        let visible = crate::services::lock::allowed(crate::services::lock::Area::Packages);
        self.bus.emit(Event::PackagesUpdated(if visible {
            self.list()
        } else {
            Vec::new()
        }));
    }

    fn announce(&self, item: &PackageItem) {
        // Do Not Disturb: the parcel list still updates, but no toast, wake-up or spoken line.
        // Privacy lock: no parcel names on the screen or out loud while the area is closed.
        if self.bus.dnd() || !crate::services::lock::allowed(crate::services::lock::Area::Packages)
        {
            return;
        }
        self.bus.emit(Event::Toast(format!(
            "{} — {}",
            item.label,
            item.status.text()
        )));
        if matches!(
            item.status,
            PackageStatus::OutForDelivery | PackageStatus::Delivered | PackageStatus::Exception
        ) {
            self.bus.emit(Event::WakeScreen);
            if !self.quiet.load(Ordering::Relaxed) {
                let line = match item.status {
                    PackageStatus::OutForDelivery => {
                        format!("Your parcel, {}, is out for delivery today.", item.label)
                    }
                    PackageStatus::Delivered => {
                        format!("Your parcel, {}, was delivered.", item.label)
                    }
                    _ => format!(
                        "There is a delivery problem with your parcel, {}.",
                        item.label
                    ),
                };
                self.bus.send(Command::Speak(line));
            }
        }
    }

    /// Add a parcel, or update the one with the same tracking number. Returns it and whether it is new.
    pub fn upsert(
        &self,
        carrier: &str,
        tracking: &str,
        label: &str,
        status: Option<PackageStatus>,
        source: &str,
    ) -> Result<(PackageItem, bool)> {
        let tracking = normalize_tracking(tracking);
        anyhow::ensure!(
            (4..=40).contains(&tracking.len()),
            "A tracking number has 4 to 40 characters"
        );
        anyhow::ensure!(
            tracking
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "A tracking number has only letters, digits and dashes"
        );
        let label = clip_label(label);
        let mut store = self.inner.lock().unwrap();
        let (item, is_new, changed) =
            if let Some(item) = store.items.iter_mut().find(|i| i.tracking == tracking) {
                let mut changed = false;
                if let Some(new) = status.filter(|s| should_advance(item.status, *s)) {
                    item.status = new;
                    item.updated = Local::now();
                    changed = true;
                }
                if source == "manual" && !label.is_empty() && item.label != label {
                    item.label = label;
                }
                (item.clone(), false, changed)
            } else {
                let carrier = match carrier.trim() {
                    "" => carrier_of_number(&tracking)
                        .filter(|c| !c.is_empty())
                        .unwrap_or("Post")
                        .to_owned(),
                    c => c.chars().take(24).collect(),
                };
                let id = store.next_id.max(1);
                store.next_id = id + 1;
                let item = PackageItem {
                    id,
                    carrier,
                    tracking,
                    label: if label.is_empty() {
                        "Parcel".into()
                    } else {
                        label
                    },
                    status: status.unwrap_or(PackageStatus::Unknown),
                    source: source.to_owned(),
                    updated: Local::now(),
                    note: String::new(),
                };
                store.items.push(item.clone());
                (item, true, false)
            };
        self.persist(&store)?;
        drop(store);
        self.emit();
        if changed
            || (is_new
                && matches!(
                    item.status,
                    PackageStatus::OutForDelivery | PackageStatus::Delivered
                ))
        {
            self.announce(&item);
        }
        Ok((item, is_new))
    }

    /// Change the label, carrier or status of one parcel by hand.
    pub fn edit(
        &self,
        id: u64,
        label: Option<&str>,
        carrier: Option<&str>,
        status: Option<PackageStatus>,
    ) -> Result<Option<PackageItem>> {
        let mut store = self.inner.lock().unwrap();
        let Some(item) = store.items.iter_mut().find(|i| i.id == id) else {
            return Ok(None);
        };
        if let Some(l) = label.map(clip_label).filter(|l| !l.is_empty()) {
            item.label = l;
        }
        if let Some(c) = carrier.map(str::trim).filter(|c| !c.is_empty()) {
            item.carrier = c.chars().take(24).collect();
        }
        let mut changed = false;
        if let Some(s) = status.filter(|s| *s != item.status) {
            item.status = s;
            item.updated = Local::now();
            changed = true;
        }
        let item = item.clone();
        self.persist(&store)?;
        drop(store);
        self.emit();
        if changed {
            self.announce(&item);
        }
        Ok(Some(item))
    }

    pub fn remove(&self, id: u64) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let before = store.items.len();
        store.items.retain(|i| i.id != id);
        let removed = store.items.len() != before;
        if removed {
            self.persist(&store)?;
            drop(store);
            self.emit();
        }
        Ok(removed)
    }

    /// A status read from the carrier. `note` is kept for the panel.
    fn set_polled(&self, id: u64, status: Option<PackageStatus>, note: &str) {
        let mut store = self.inner.lock().unwrap();
        let Some(item) = store.items.iter_mut().find(|i| i.id == id) else {
            return;
        };
        let advance = status.filter(|s| should_advance(item.status, *s));
        if advance.is_none() && item.note == note {
            return;
        }
        item.note = note.to_owned();
        if let Some(s) = advance {
            item.status = s;
            item.updated = Local::now();
        }
        let item = item.clone();
        let _ = self.persist(&store);
        drop(store);
        self.emit();
        if advance.is_some() {
            self.announce(&item);
        }
    }

    fn unseen(&self, uids: &[u64]) -> Vec<u64> {
        let store = self.inner.lock().unwrap();
        uids.iter()
            .copied()
            .filter(|u| !store.seen_uids.contains(u))
            .collect()
    }

    fn mark_seen(&self, uid: u64) {
        let mut store = self.inner.lock().unwrap();
        store.seen_uids.push(uid);
        let extra = store.seen_uids.len().saturating_sub(MAX_SEEN_UIDS);
        store.seen_uids.drain(..extra);
        let _ = self.persist(&store);
    }

    /// Drop parcels delivered long ago.
    fn prune(&self) {
        let limit = Local::now() - chrono::Duration::days(KEEP_DELIVERED_DAYS);
        let mut store = self.inner.lock().unwrap();
        let before = store.items.len();
        store
            .items
            .retain(|i| i.status != PackageStatus::Delivered || i.updated > limit);
        if store.items.len() != before {
            let _ = self.persist(&store);
            drop(store);
            self.emit();
        }
    }
}

/// Parse a status word from the voice tool or the panel ("out_for_delivery", "Delivered", …).
pub fn parse_status(raw: &str) -> Option<PackageStatus> {
    match raw.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
        "unknown" | "tracking" => Some(PackageStatus::Unknown),
        "ordered" => Some(PackageStatus::Ordered),
        "shipped" => Some(PackageStatus::Shipped),
        "in_transit" | "intransit" => Some(PackageStatus::InTransit),
        "out_for_delivery" | "outfordelivery" | "out_for_delivery_today" => {
            Some(PackageStatus::OutForDelivery)
        }
        "delivered" => Some(PackageStatus::Delivered),
        "exception" | "problem" | "delivery_problem" => Some(PackageStatus::Exception),
        _ => None,
    }
}

/// One line per parcel, for the voice tool.
pub fn spoken_list(items: &[PackageItem]) -> String {
    if items.is_empty() {
        return "No parcels are being tracked.".into();
    }
    items
        .iter()
        .map(|i| {
            format!(
                "#{} {} ({} {}): {}",
                i.id,
                i.label,
                i.carrier,
                i.tracking,
                i.status.text()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Look at new emails for shipping notices. Without an email account this quietly does nothing.
pub async fn scan_email(st: &ServiceState) -> Result<usize> {
    let recent = email::list_recent(&st.config, 20).await?;
    let uids: Vec<u64> = recent.iter().map(|m| m.uid).collect();
    let unseen = st.packages.unseen(&uids);
    let mut found = 0;
    for mail in recent.iter().filter(|m| unseen.contains(&m.uid)) {
        if looks_like_shipping(&mail.from, &mail.subject) {
            let msg = email::read_message(&st.config, mail.uid).await?;
            if let Some(x) = parse_shipping_email(&mail.from, &mail.subject, &msg.body) {
                st.packages
                    .upsert(&x.carrier, &x.tracking, &x.label, Some(x.status), "email")?;
                found += 1;
            }
        }
        st.packages.mark_seen(mail.uid);
    }
    Ok(found)
}

/// Ask the carriers that answer in JSON. Offline or blocked: the parcel keeps its status.
pub async fn poll_carriers(st: &ServiceState, http: &reqwest::Client) {
    let dhl_key = st.config.secret("DHL_API_KEY").filter(|k| !k.is_empty());
    for item in st
        .packages
        .list()
        .into_iter()
        .filter(|i| i.status != PackageStatus::Delivered)
    {
        let Some(url) = poll_endpoint(&item, dhl_key.is_some()) else {
            continue;
        };
        let mut req = http.get(&url).header("Accept", "application/json");
        if let (true, Some(key)) = (url.contains("dhl.com"), &dhl_key) {
            req = req.header("DHL-API-Key", key);
        }
        let answer = match req.send().await {
            Ok(resp) if resp.status().is_success() => resp.json::<Value>().await.ok(),
            Ok(_) => None,
            // Offline: say nothing and try again next time.
            Err(_) => return,
        };
        match answer {
            Some(v) => st
                .packages
                .set_polled(item.id, status_from_tracking_json(&v), ""),
            None => st
                .packages
                .set_polled(item.id, None, "Live tracking unavailable"),
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // The list on the screen follows the lock: hidden when it closes, back when it opens.
    let mut ev = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::LockState { .. }) => st_ev.packages.emit(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    rt.spawn(async move {
        let http = match reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("homepot")
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("packages: no http client: {e}");
                return;
            }
        };
        tokio::time::sleep(Duration::from_secs(20)).await;
        let mut last_poll: Option<std::time::Instant> = None;
        loop {
            st.packages.set_quiet(st.settings.snapshot().night_mode);
            st.packages.prune();
            if let Err(e) = scan_email(&st).await {
                tracing::debug!("packages: email scan skipped: {e:#}");
            }
            if last_poll.map_or(true, |t| t.elapsed() >= POLL_EVERY) {
                last_poll = Some(std::time::Instant::now());
                poll_carriers(&st, &http).await;
            }
            // Mail is read every 10 minutes at the desk, slower on battery, not at all in School Carry Mode.
            crate::services::power_save::poll_sleep(EMAIL_SCAN_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carrier_and_tracking_number_come_out_of_shipping_emails() {
        // AliExpress / Cainiao
        let x = parse_shipping_email(
            "AliExpress <transaction@notice.aliexpress.com>",
            "Your order has been shipped",
            "Good news! Item: 5.0-inch Screen Tracking number: LP00412345678901 Carrier: Cainiao Standard",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("AliExpress", "LP00412345678901")
        );
        assert_eq!(x.label, "5.0-inch Screen");
        assert_eq!(x.status, PackageStatus::Shipped);

        // Amazon
        let x = parse_shipping_email(
            "Amazon.es <shipment-tracking@amazon.es>",
            "Your package with \"Raspberry Pi 5\" is out for delivery",
            "Track your package: TBA123456789012. Order 402-1234567-7654321.",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("Amazon", "TBA123456789012")
        );
        assert_eq!(x.label, "Raspberry Pi 5");
        assert_eq!(x.status, PackageStatus::OutForDelivery);

        // Amazon without a TBA number: the order number stands in
        let x = parse_shipping_email(
            "Amazon <auto-confirm@amazon.de>",
            "Versandt: Ihre Bestellung",
            "Bestellung 302-7654321-1234567 wurde versandt.",
        )
        .unwrap();
        assert_eq!(x.tracking, "302-7654321-1234567");

        // Correos
        let x = parse_shipping_email(
            "Correos <noreply@correos.es>",
            "Tu envío está en camino",
            "Número de envío: PQ4F6P0700000010128001X",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("Correos", "PQ4F6P0700000010128001X")
        );
        assert_eq!(x.status, PackageStatus::InTransit);

        // DHL (plain digits, known only through the sender)
        let x = parse_shipping_email(
            "DHL Paket <noreply@dhl.de>",
            "Ihre Sendung ist unterwegs",
            "Sendungsnummer 00340434161094042557 Artikel: USB-C Kabel",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("DHL", "00340434161094042557")
        );
        assert_eq!(x.label, "USB-C Kabel");

        // UPS
        let x = parse_shipping_email(
            "UPS <mcinfo@ups.com>",
            "UPS Update: Package Scheduled for Delivery Today",
            "Tracking Number: 1Z999AA10123456784",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("UPS", "1Z999AA10123456784")
        );
        assert_eq!(x.status, PackageStatus::OutForDelivery);

        // NKON: the shop is shown, the number is the carrier's
        let x = parse_shipping_email(
            "NKON <info@nkon.nl>",
            "Your order has been shipped",
            "Product: 4x Samsung 50E 21700. Tracking code: 3SNKON123456789",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("NKON", "3SNKON123456789")
        );
        assert_eq!(x.label, "4x Samsung 50E 21700");

        // GLS
        let x = parse_shipping_email(
            "GLS <noreply@gls-group.eu>",
            "Your parcel is on its way",
            "Parcel number: 12345678901",
        )
        .unwrap();
        assert_eq!(
            (x.carrier.as_str(), x.tracking.as_str()),
            ("GLS", "12345678901")
        );

        // A postal number says where it comes from
        assert_eq!(
            find_tracking("Código RR123456789ES", None).unwrap(),
            ("Correos".to_owned(), "RR123456789ES".to_owned())
        );
        assert_eq!(carrier_of_number("LY123456789CN"), Some("AliExpress"));

        // Not shipping mail
        assert!(parse_shipping_email(
            "Bob <bob@example.com>",
            "Lunch on Friday?",
            "See you at 12."
        )
        .is_none());
        assert!(!looks_like_shipping(
            "Bob <bob@example.com>",
            "Lunch on Friday?"
        ));
        assert!(looks_like_shipping(
            "x@example.com",
            "Ihr Paket wurde versandt"
        ));
    }

    #[test]
    fn status_only_moves_forward() {
        assert_eq!(
            status_from_text("your parcel has been delivered"),
            Some(PackageStatus::Delivered)
        );
        assert_eq!(status_from_text("it will be delivered tomorrow"), None);
        assert_eq!(
            status_from_text("wird heute zugestellt"),
            Some(PackageStatus::OutForDelivery)
        );
        assert!(should_advance(
            PackageStatus::Shipped,
            PackageStatus::OutForDelivery
        ));
        assert!(!should_advance(
            PackageStatus::OutForDelivery,
            PackageStatus::Shipped
        ));
        assert!(!should_advance(
            PackageStatus::Delivered,
            PackageStatus::Exception
        ));
        assert!(should_advance(
            PackageStatus::InTransit,
            PackageStatus::Exception
        ));

        let json: Value = serde_json::from_str(
            r#"{"module":[{"mailNo":"LP1","statusDesc":"In transit","detailList":[
                {"standerdDesc":"Shipment dispatched","time":1},{"standerdDesc":"Out for delivery","time":2}],
                "comment":"Delivered to you soon"}]}"#,
        )
        .unwrap();
        assert_eq!(
            status_from_tracking_json(&json),
            Some(PackageStatus::OutForDelivery)
        );
    }

    #[test]
    fn parcels_are_saved_announced_and_removed() {
        let dir = std::env::temp_dir().join(format!("homepot-packages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let mut commands = bus.subscribe_commands();
        let svc = PackageService::new_in(bus.clone(), &dir);

        let (item, is_new) = svc
            .upsert(
                "Amazon",
                "tba 123456789012",
                "Raspberry Pi 5",
                Some(PackageStatus::Shipped),
                "manual",
            )
            .unwrap();
        assert!(is_new);
        assert_eq!(item.tracking, "TBA123456789012");
        assert!(svc.upsert("", "x", "", None, "manual").is_err());

        // The same number again: updated, not doubled; an older status is ignored.
        let (again, is_new) = svc
            .upsert(
                "Amazon",
                "TBA123456789012",
                "",
                Some(PackageStatus::OutForDelivery),
                "email",
            )
            .unwrap();
        assert!(!is_new);
        assert_eq!(again.status, PackageStatus::OutForDelivery);
        svc.upsert(
            "Amazon",
            "TBA123456789012",
            "",
            Some(PackageStatus::Shipped),
            "email",
        )
        .unwrap();
        assert_eq!(svc.list().len(), 1);
        assert_eq!(
            headline(&svc.list()),
            "Raspberry Pi 5 — Out for Delivery Today"
        );

        let mut toasts = Vec::new();
        let mut last_list = Vec::new();
        while let Ok(ev) = events.try_recv() {
            match ev {
                Event::Toast(t) => toasts.push(t),
                Event::PackagesUpdated(l) => last_list = l,
                _ => {}
            }
        }
        assert_eq!(
            toasts,
            vec!["Raspberry Pi 5 — Out for Delivery Today".to_owned()]
        );
        assert_eq!(last_list.len(), 1);
        assert!(
            matches!(commands.try_recv(), Ok(Command::Speak(s)) if s.contains("out for delivery"))
        );

        // Survives a restart.
        let reloaded = PackageService::new_in(bus, &dir);
        assert_eq!(reloaded.list()[0].label, "Raspberry Pi 5");
        assert!(reloaded
            .edit(item.id, Some("Pi 5"), None, Some(PackageStatus::Delivered))
            .unwrap()
            .is_some());
        assert_eq!(reloaded.list()[0].status, PackageStatus::Delivered);
        assert!(reloaded.remove(item.id).unwrap());
        assert!(!reloaded.remove(item.id).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
