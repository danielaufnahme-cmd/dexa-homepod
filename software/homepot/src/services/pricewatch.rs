//! Price-drop and back-in-stock watcher.
//!
//! Items `{url, label, target_price, currency}` are managed in the web panel (or by voice). Once a day (after
//! `[pricewatch] check_hour`, default 9) and on "check now" every page is fetched (http/https, public hosts only,
//! 1.5 MB, 15 s), the price and the availability are read out of the page, and the owner is told when the price
//! is at or below the target (or falls again below the last alert) or an item is back in stock: feed
//! notification, ntfy and Matrix.
//!
//! The page is untrusted data: only a number, a currency code and an in-stock flag are taken from it.
//! Reading order: JSON-LD `Product` / `Offer`, then `og:price:amount` / `product:price:amount` / `itemprop=price`,
//! then a conservative text search for a price right after the word "price".

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use chrono::Timelike;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::services::netfetch::{self, Policy};
use crate::services::ServiceState;

pub const MAX_ITEMS: usize = 50;
const MAX_PAGE_BYTES: usize = 1_500_000;
const PAGE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PriceWatchConfig {
    pub enabled: bool,
    pub check_hour: u32,
}

impl Default for PriceWatchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            check_hour: 9,
        }
    }
}

// ------------------------------------------------------------------ parsing a product page

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProductInfo {
    pub price: Option<f64>,
    pub currency: Option<String>,
    pub in_stock: Option<bool>,
}

/// "1.299,00" -> 1299.0, "12,99" -> 12.99, "$1,299.50" -> 1299.5. None for anything that is not a sane price.
pub fn parse_price_str(raw: &str) -> Option<f64> {
    let kept: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        .collect();
    let kept = kept.trim_matches(|c| c == '.' || c == ',');
    if kept.is_empty() {
        return None;
    }
    let single = |ch: char, at: usize| -> Option<char> {
        // one separator: "12,99" is a decimal, "1,299" and "1.299.000" are thousands
        (kept.matches(ch).count() == 1 && !(kept.len() - at - 1 == 3 && at > 0)).then_some(ch)
    };
    let decimal = match (kept.rfind('.'), kept.rfind(',')) {
        (Some(d), Some(c)) => Some(if d > c { '.' } else { ',' }),
        (Some(d), None) => single('.', d),
        (None, Some(c)) => single(',', c),
        (None, None) => None,
    };
    let mut text = String::new();
    for (i, ch) in kept.char_indices() {
        match ch {
            '.' | ',' => {
                if Some(ch) == decimal && Some(i) == kept.rfind(ch) {
                    text.push('.');
                }
            }
            d => text.push(d),
        }
    }
    let v: f64 = text.parse().ok()?;
    (v.is_finite() && v > 0.0 && v < 10_000_000.0).then_some((v * 100.0).round() / 100.0)
}

fn currency_code(raw: &str) -> Option<String> {
    let t = raw.trim();
    let up = t.to_ascii_uppercase();
    if up.len() == 3 && up.chars().all(|c| c.is_ascii_uppercase()) {
        return Some(up);
    }
    Some(
        match t {
            "€" => "EUR",
            "$" => "USD",
            "£" => "GBP",
            "Kč" | "kč" | "KČ" => "CZK",
            "zł" => "PLN",
            _ => return None,
        }
        .to_owned(),
    )
}

/// `https://schema.org/InStock` and friends.
fn availability_of(text: &str) -> Option<bool> {
    let t = text.to_ascii_lowercase().replace([' ', '_', '-'], "");
    if t.contains("outofstock")
        || t.contains("soldout")
        || t.contains("discontinued")
        || t.contains("preorder")
        || t.contains("backorder")
        || t.contains("presale")
        || t == "false"
    {
        Some(false)
    } else if t.contains("instock")
        || t.contains("limitedavailability")
        || t.contains("onlineonly")
        || t.contains("instoreonly")
        || t == "true"
    {
        Some(true)
    } else {
        None
    }
}

fn price_of_value(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|p| *p > 0.0 && *p < 10_000_000.0),
        Value::String(s) => parse_price_str(s),
        _ => None,
    }
}

fn is_product(v: &Value) -> bool {
    match v.get("@type") {
        Some(Value::String(s)) => s == "Product" || s.ends_with("/Product"),
        Some(Value::Array(a)) => a.iter().any(|t| t.as_str() == Some("Product")),
        _ => false,
    }
}

fn read_offers(offers: &Value, info: &mut ProductInfo) {
    match offers {
        Value::Array(a) => a.iter().for_each(|o| read_offers(o, info)),
        Value::Object(_) => {
            if let Some(inner) = offers.get("offers") {
                read_offers(inner, info);
            }
            let price = offers
                .get("price")
                .and_then(price_of_value)
                .or_else(|| offers.get("lowPrice").and_then(price_of_value))
                .or_else(|| {
                    offers
                        .get("priceSpecification")
                        .and_then(|p| if p.is_array() { p.get(0) } else { Some(p) })
                        .and_then(|p| p.get("price"))
                        .and_then(price_of_value)
                });
            if let Some(p) = price {
                if info.price.is_none_or(|old| p < old) {
                    info.price = Some(p);
                    info.currency = offers
                        .get("priceCurrency")
                        .and_then(Value::as_str)
                        .and_then(currency_code)
                        .or(info.currency.take());
                }
            }
            if let Some(a) = offers
                .get("availability")
                .and_then(Value::as_str)
                .and_then(availability_of)
            {
                info.in_stock = Some(info.in_stock.unwrap_or(false) || a);
            }
        }
        _ => {}
    }
}

fn walk_ld(v: &Value, info: &mut ProductInfo, depth: usize) {
    if depth > 8 {
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|x| walk_ld(x, info, depth + 1)),
        Value::Object(m) => {
            if is_product(v) {
                if let Some(o) = m.get("offers") {
                    read_offers(o, info);
                }
            }
            if let Some(g) = m.get("@graph") {
                walk_ld(g, info, depth + 1);
            }
        }
        _ => {}
    }
}

fn script_blocks(html: &str, lower: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = lower[pos..].find("<script") {
        let start = pos + i;
        let Some(tag_end) = lower[start..].find('>') else {
            break;
        };
        let tag = &lower[start..start + tag_end];
        let body_start = start + tag_end + 1;
        let end = lower[body_start..]
            .find("</script")
            .map(|e| body_start + e)
            .unwrap_or(lower.len());
        if tag.contains("ld+json") {
            out.push(html[body_start..end].to_owned());
        }
        pos = end.max(body_start);
    }
    out
}

/// Value of attribute `name` inside one tag (`<meta property="x" content="y">`).
fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find(name) {
        let at = from + i;
        let before_ok = at == 0
            || low.as_bytes()[at - 1].is_ascii_whitespace()
            || low.as_bytes()[at - 1] == b'"'
            || low.as_bytes()[at - 1] == b'\'';
        let rest = low[at + name.len()..].trim_start();
        if before_ok && rest.starts_with('=') {
            let eq = at + name.len() + (low[at + name.len()..].len() - rest.len()) + 1;
            let raw = tag[eq..].trim_start();
            let q = raw.chars().next()?;
            return if q == '"' || q == '\'' {
                let inner = &raw[1..];
                inner.find(q).map(|e| decode_entities(&inner[..e]))
            } else {
                Some(decode_entities(
                    raw.split(|c: char| c.is_whitespace() || c == '>')
                        .next()
                        .unwrap_or(""),
                ))
            };
        }
        from = at + name.len();
    }
    None
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&euro;", "€")
        .replace("&#8364;", "€")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Every `<tag ...>` that starts with `<name`, as (tag text, index just after it).
fn tags<'a>(html: &'a str, lower: &str, name: &str) -> Vec<(&'a str, usize)> {
    let pat = format!("<{name}");
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = lower[pos..].find(&pat) {
        let start = pos + i;
        let Some(e) = lower[start..].find('>') else {
            break;
        };
        out.push((&html[start..start + e], start + e + 1));
        pos = start + e + 1;
    }
    out
}

fn strip_to_text(html: &str, lower: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < html.len() {
        if bytes[i] == b'<' {
            // skip script / style bodies completely
            for skip in ["script", "style"] {
                if lower[i..].starts_with(&format!("<{skip}")) {
                    let close = format!("</{skip}");
                    i = lower[i..].find(&close).map(|e| i + e).unwrap_or(html.len());
                }
            }
            let end = html[i..].find('>').map(|e| i + e + 1).unwrap_or(html.len());
            out.push(' ');
            i = end;
        } else {
            let ch = html[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    decode_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Currency symbols and the ISO codes the text fallback believes (anything else next to a number is just a word).
fn known_currency(t: &str) -> Option<String> {
    const CODES: &[&str] = &[
        "EUR", "USD", "GBP", "CZK", "PLN", "CHF", "SEK", "NOK", "DKK", "CAD", "AUD", "JPY", "HUF",
        "RON", "BGN", "NZD", "MXN", "BRL", "INR", "TRY",
    ];
    let t = t.trim();
    let up = t.to_ascii_uppercase();
    if CODES.contains(&up.as_str()) {
        return Some(up);
    }
    currency_code(t)
        .filter(|c| !c.chars().all(|ch| ch.is_ascii_uppercase()) || CODES.contains(&c.as_str()))
}

/// A price like "€ 12,99", "12.99 EUR", "$1,299.50" at the start of `s` (symbol or code right next to the number).
fn leading_price(s: &str) -> Option<(f64, Option<String>)> {
    let s = s.trim_start_matches(|c: char| c == ':' || c.is_whitespace() || c == '-' || c == ',');
    let first = s.find(|c: char| c.is_ascii_digit())?;
    if first > 4 {
        return None;
    }
    let before = s[..first].trim();
    let pre = if before.is_empty() {
        None
    } else {
        Some(known_currency(before)?)
    };
    let chars: Vec<(usize, char)> = s[first..].char_indices().collect();
    let mut end = chars.len();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        if c.is_ascii_digit() || c == '.' || c == ',' {
            i += 1;
        } else if (c == ' ' || c == '\u{a0}')
            && chars
                .get(i + 1..i + 4)
                .is_some_and(|g| g.iter().all(|(_, d)| d.is_ascii_digit()))
            && !chars.get(i + 4).is_some_and(|(_, d)| d.is_ascii_digit())
        {
            i += 1;
        } else {
            end = i;
            break;
        }
    }
    let byte_end = first + chars.get(end).map(|(b, _)| *b).unwrap_or(s.len() - first);
    let num = s[first..byte_end]
        .trim_end_matches(['.', ','])
        .replace([' ', '\u{a0}'], "");
    let after = s[byte_end..].trim_start();
    let token: String = after
        .chars()
        .take_while(|c| c.is_alphabetic() || matches!(c, '€' | '$' | '£'))
        .collect();
    let post = if token.is_empty() {
        None
    } else {
        known_currency(&token)
    };
    let cur = pre.or(post)?; // a bare number is not a price
    parse_price_str(&num).map(|p| (p, Some(cur)))
}

/// Read price, currency and availability out of a product page.
pub fn parse_product(html: &str) -> ProductInfo {
    let lower = html.to_ascii_lowercase();
    let mut info = ProductInfo::default();

    for block in script_blocks(html, &lower) {
        if let Ok(v) = serde_json::from_str::<Value>(block.trim()) {
            walk_ld(&v, &mut info, 0);
        }
    }

    // meta tags and microdata
    let mut meta_price = None;
    let mut meta_cur = None;
    let mut meta_avail = None;
    for (tag, _) in tags(html, &lower, "meta") {
        let key = attr(tag, "property")
            .or_else(|| attr(tag, "name"))
            .or_else(|| attr(tag, "itemprop"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let Some(content) = attr(tag, "content") else {
            continue;
        };
        match key.as_str() {
            "og:price:amount" | "product:price:amount" | "price" => {
                meta_price = meta_price.or_else(|| parse_price_str(&content))
            }
            "og:price:currency" | "product:price:currency" | "pricecurrency" => {
                meta_cur = meta_cur.or_else(|| currency_code(&content))
            }
            "og:availability" | "product:availability" | "availability" => {
                meta_avail = meta_avail.or_else(|| availability_of(&content))
            }
            _ => {}
        }
    }
    let mut micro_price = None;
    let mut micro_cur = None;
    let mut micro_avail = None;
    for name in ["span", "div", "p", "link", "data", "strong", "b", "td"] {
        for (tag, after) in tags(html, &lower, name) {
            let Some(prop) = attr(tag, "itemprop") else {
                continue;
            };
            let value = attr(tag, "content")
                .or_else(|| attr(tag, "href"))
                .or_else(|| attr(tag, "value"))
                .unwrap_or_else(|| {
                    let end = lower[after..]
                        .find('<')
                        .map(|e| after + e)
                        .unwrap_or(html.len());
                    html[after..end].trim().to_owned()
                });
            match prop.to_ascii_lowercase().as_str() {
                "price" => micro_price = micro_price.or_else(|| parse_price_str(&value)),
                "pricecurrency" => micro_cur = micro_cur.or_else(|| currency_code(&value)),
                "availability" => micro_avail = micro_avail.or_else(|| availability_of(&value)),
                _ => {}
            }
        }
    }
    if info.price.is_none() {
        info.price = meta_price.or(micro_price);
        if info.price.is_some() {
            info.currency = meta_cur.clone().or(micro_cur.clone());
        }
    }
    if info.currency.is_none() {
        info.currency = meta_cur.or(micro_cur);
    }
    if info.in_stock.is_none() {
        info.in_stock = meta_avail.or(micro_avail);
    }

    // conservative text fallback
    if info.price.is_none() || info.in_stock.is_none() {
        let text = strip_to_text(html, &lower);
        let tl = text.to_lowercase();
        if info.price.is_none() {
            'outer: for word in ["price", "precio", "preis", "prix", "cena", "prijs", "now"] {
                let mut from = 0;
                while let Some(i) = tl[from..].find(word) {
                    let at = from + i + word.len();
                    let window: String = text
                        .chars()
                        .skip(tl[..at].chars().count())
                        .take(40)
                        .collect();
                    if let Some((p, cur)) = leading_price(&window) {
                        info.price = Some(p);
                        info.currency = info.currency.take().or(cur);
                        break 'outer;
                    }
                    from = at;
                }
            }
        }
        if info.in_stock.is_none() {
            let out = [
                "out of stock",
                "sold out",
                "agotado",
                "ausverkauft",
                "nicht verfügbar",
                "vyprodáno",
                "currently unavailable",
                "no disponible",
            ];
            let inn = [
                "in stock",
                "en stock",
                "auf lager",
                "skladem",
                "add to cart",
                "add to basket",
                "añadir al carrito",
                "in den warenkorb",
            ];
            info.in_stock = if out.iter().any(|w| tl.contains(w)) {
                Some(false)
            } else if inn.iter().any(|w| tl.contains(w)) {
                Some(true)
            } else {
                None
            };
        }
    }
    info
}

// ------------------------------------------------------------------ alerts

#[derive(Debug, Clone, PartialEq)]
pub enum Alert {
    PriceDrop { price: f64 },
    BackInStock,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchItem {
    pub id: u64,
    pub url: String,
    pub label: String,
    /// Alert at or below this price; 0 = only watch the stock.
    pub target_price: f64,
    pub currency: String,
    #[serde(default)]
    pub last_price: Option<f64>,
    #[serde(default)]
    pub in_stock: Option<bool>,
    #[serde(default)]
    pub last_checked: String,
    #[serde(default)]
    pub last_error: String,
    /// The price we last alerted at; a new price alert needs a lower one (or the price going above the target in between).
    #[serde(default)]
    pub alerted_price: Option<f64>,
}

/// What to tell the owner after a check, and the new `alerted_price`. Pure.
pub fn decide(
    item: &WatchItem,
    price: Option<f64>,
    in_stock: Option<bool>,
) -> (Vec<Alert>, Option<f64>) {
    let mut alerts = Vec::new();
    let mut alerted = item.alerted_price;
    if let Some(p) = price {
        if item.target_price > 0.0 && p <= item.target_price + 1e-9 {
            if alerted.is_none_or(|a| p < a - 0.005) {
                alerts.push(Alert::PriceDrop { price: p });
                alerted = Some(p);
            }
        } else if item.target_price > 0.0 {
            alerted = None;
        }
    }
    if item.in_stock == Some(false) && in_stock == Some(true) {
        alerts.push(Alert::BackInStock);
    }
    (alerts, alerted)
}

// ------------------------------------------------------------------ store and service

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    items: Vec<WatchItem>,
    #[serde(default)]
    last_daily: String,
}

pub struct PriceWatch {
    path: PathBuf,
    inner: Mutex<Stored>,
    allow_private: AtomicBool,
    busy: AtomicBool,
}

pub fn money(price: f64, currency: &str) -> String {
    format!("{price:.2} {currency}").trim().to_owned()
}

impl PriceWatch {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("state").join("pricewatch.json");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            inner: Mutex::new(stored),
            allow_private: AtomicBool::new(false),
            busy: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub fn allow_private_for_test(&self) {
        self.allow_private.store(true, Ordering::Relaxed);
    }

    fn policy(&self) -> Policy {
        Policy {
            max_bytes: MAX_PAGE_BYTES,
            timeout: PAGE_TIMEOUT,
            allow_private: self.allow_private.load(Ordering::Relaxed),
        }
    }

    fn persist(&self, s: &Stored) {
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(s) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn list(&self) -> Vec<WatchItem> {
        self.inner.lock().unwrap().items.clone()
    }

    pub fn get(&self, id: u64) -> Option<WatchItem> {
        self.inner
            .lock()
            .unwrap()
            .items
            .iter()
            .find(|i| i.id == id)
            .cloned()
    }

    pub fn add(
        &self,
        url: &str,
        label: &str,
        target_price: f64,
        currency: &str,
    ) -> Result<WatchItem> {
        let u = netfetch::check_url(url, self.allow_private.load(Ordering::Relaxed))?;
        let label: String = label
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(80)
            .collect();
        if !(0.0..10_000_000.0).contains(&target_price) || !target_price.is_finite() {
            bail!("The target price is not a sensible number");
        }
        let currency = currency.trim().to_ascii_uppercase();
        if !currency.is_empty()
            && !(currency.len() == 3 && currency.chars().all(|c| c.is_ascii_uppercase()))
        {
            bail!("The currency must be a 3-letter code like EUR");
        }
        let mut g = self.inner.lock().unwrap();
        if g.items.len() >= MAX_ITEMS {
            bail!("You can watch at most {MAX_ITEMS} items");
        }
        g.next_id = g.next_id.max(1);
        let id = g.next_id;
        g.next_id += 1;
        let label = if label.is_empty() {
            u.host_str().unwrap_or("Item").to_owned()
        } else {
            label
        };
        let item = WatchItem {
            id,
            url: u.to_string(),
            label,
            target_price,
            currency,
            last_price: None,
            in_stock: None,
            last_checked: String::new(),
            last_error: String::new(),
            alerted_price: None,
        };
        g.items.push(item.clone());
        self.persist(&g);
        Ok(item)
    }

    pub fn remove(&self, id: u64) -> bool {
        let mut g = self.inner.lock().unwrap();
        let before = g.items.len();
        g.items.retain(|i| i.id != id);
        let changed = g.items.len() != before;
        if changed {
            self.persist(&g);
        }
        changed
    }

    /// Fetch one page and update the item. Returns the alerts to send.
    pub async fn check(&self, id: u64) -> Result<(WatchItem, Vec<Alert>)> {
        let item = self
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("No such item"))?;
        let fetched = netfetch::fetch(&item.url, self.policy()).await;
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let mut g = self.inner.lock().unwrap();
        let Some(cur) = g.items.iter_mut().find(|i| i.id == id) else {
            bail!("The item was removed")
        };
        cur.last_checked = now;
        let result = match fetched {
            Err(e) => {
                cur.last_error = e.to_string().chars().take(160).collect();
                Vec::new()
            }
            Ok((_, bytes)) => {
                let info = parse_product(&String::from_utf8_lossy(&bytes));
                cur.last_error.clear();
                let mut price = info.price;
                if let (Some(_), Some(pc)) = (price, info.currency.as_deref()) {
                    if !cur.currency.is_empty() && cur.currency != pc {
                        cur.last_error = format!("The page shows {pc}, not {}", cur.currency);
                        price = None;
                    } else if cur.currency.is_empty() {
                        cur.currency = pc.to_owned();
                    }
                }
                if price.is_none() && info.in_stock.is_none() && cur.last_error.is_empty() {
                    cur.last_error = "No price or stock information found on the page".into();
                }
                let (alerts, alerted) = decide(cur, price, info.in_stock);
                if price.is_some() {
                    cur.last_price = price;
                }
                if info.in_stock.is_some() {
                    cur.in_stock = info.in_stock;
                }
                cur.alerted_price = alerted;
                alerts
            }
        };
        let item = cur.clone();
        self.persist(&g);
        Ok((item, result))
    }

    fn mark_daily(&self, date: &str) {
        let mut g = self.inner.lock().unwrap();
        g.last_daily = date.to_owned();
        self.persist(&g);
    }

    fn daily_due(&self, now: chrono::DateTime<chrono::Local>, check_hour: u32) -> bool {
        now.hour() >= check_hour
            && self.inner.lock().unwrap().last_daily != now.format("%Y-%m-%d").to_string()
    }
}

/// Check every item (or one) and tell the owner what is new. Returns (items checked, alerts sent).
pub async fn check_and_alert(st: &Arc<ServiceState>, only: Option<u64>) -> (usize, usize) {
    let pw = &st.daily.prices;
    if pw.busy.swap(true, Ordering::AcqRel) {
        return (0, 0);
    }
    let ids: Vec<u64> = match only {
        Some(id) => vec![id],
        None => pw.list().iter().map(|i| i.id).collect(),
    };
    let (mut checked, mut sent) = (0, 0);
    for id in ids {
        match pw.check(id).await {
            Ok((item, alerts)) => {
                checked += 1;
                for a in alerts {
                    sent += 1;
                    let (title, text) = match a {
                        Alert::PriceDrop { price } => (
                            format!("Price drop: {}", item.label),
                            format!(
                                "{} is now {} (target {}).",
                                item.label,
                                money(price, &item.currency),
                                money(item.target_price, &item.currency)
                            ),
                        ),
                        Alert::BackInStock => (
                            format!("Back in stock: {}", item.label),
                            format!("{} is available again.", item.label),
                        ),
                    };
                    crate::services::daily::alert_owner(st, "price", &title, &text);
                }
            }
            Err(e) => tracing::debug!("pricewatch: {e}"),
        }
    }
    pw.busy.store(false, Ordering::Release);
    (checked, sent)
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: PriceWatchConfig = st.config.section("pricewatch");
    if !cfg.enabled {
        return;
    }
    rt.spawn(async move {
        loop {
            // A desk-only job: it waits while a carry mode is on.
            crate::services::power_save::desk_sleep(Duration::from_secs(60)).await;
            let now = chrono::Local::now();
            if st.daily.prices.daily_due(now, cfg.check_hour.min(23)) {
                st.daily
                    .prices
                    .mark_daily(&now.format("%Y-%m-%d").to_string());
                if !st.daily.prices.list().is_empty() {
                    check_and_alert(&st, None).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSONLD: &str = r#"<html><head><script type="application/ld+json">
      {"@context":"https://schema.org","@graph":[{"@type":"WebSite","name":"Shop"},
       {"@type":"Product","name":"Kettle","offers":{"@type":"Offer","price":"39.90","priceCurrency":"EUR","availability":"https://schema.org/InStock"}}]}
      </script></head><body>Hello</body></html>"#;

    #[test]
    fn json_ld_product_with_graph_offer() {
        let p = parse_product(JSONLD);
        assert_eq!(
            p,
            ProductInfo {
                price: Some(39.9),
                currency: Some("EUR".into()),
                in_stock: Some(true)
            }
        );
    }

    #[test]
    fn json_ld_offer_list_and_aggregate_offer() {
        let html = r#"<script type='application/ld+json'>[{"@type":"Product","offers":[
            {"@type":"Offer","price":59.5,"priceCurrency":"USD","availability":"OutOfStock"},
            {"@type":"Offer","price":49,"priceCurrency":"USD","availability":"http://schema.org/InStock"}]}]</script>"#;
        let p = parse_product(html);
        assert_eq!(
            (p.price, p.currency.as_deref(), p.in_stock),
            (Some(49.0), Some("USD"), Some(true))
        );
        let agg = r#"<script type="application/ld+json">{"@type":"Product","offers":{"@type":"AggregateOffer","lowPrice":"12,50","priceCurrency":"GBP"}}</script>"#;
        assert_eq!(parse_product(agg).price, Some(12.5));
        let out = r#"<script type="application/ld+json">{"@type":"Product","offers":{"price":10,"priceCurrency":"EUR","availability":"https://schema.org/SoldOut"}}</script>"#;
        assert_eq!(parse_product(out).in_stock, Some(false));
    }

    #[test]
    fn open_graph_and_microdata() {
        let og = r#"<head><meta property="og:price:amount" content="1.299,00"><meta property="og:price:currency" content="EUR">
            <meta property="og:availability" content="out of stock"></head>"#;
        assert_eq!(
            parse_product(og),
            ProductInfo {
                price: Some(1299.0),
                currency: Some("EUR".into()),
                in_stock: Some(false)
            }
        );
        let micro = r#"<div itemscope itemtype="https://schema.org/Product"><meta itemprop="priceCurrency" content="CZK">
            <span itemprop="price" content="249.00">249 Kč</span><link itemprop="availability" href="https://schema.org/InStock"></div>"#;
        assert_eq!(
            parse_product(micro),
            ProductInfo {
                price: Some(249.0),
                currency: Some("CZK".into()),
                in_stock: Some(true)
            }
        );
        let text_in_span = r#"<span itemprop="price">$19.99</span>"#;
        assert_eq!(parse_product(text_in_span).price, Some(19.99));
    }

    #[test]
    fn the_text_fallback_is_conservative() {
        let html = r#"<body><script>var price = 5;</script><style>.price{}</style><h1>Lamp</h1><p>Price: €&nbsp;24,95 incl. VAT</p><p>Sold out</p></body>"#;
        let p = parse_product(html);
        assert_eq!(
            (p.price, p.currency.as_deref(), p.in_stock),
            (Some(24.95), Some("EUR"), Some(false))
        );
        // a bare number near the word is not a price
        assert_eq!(
            parse_product("<p>Price list version 2024 and 15 items</p>").price,
            None
        );
        assert_eq!(parse_product("<html></html>"), ProductInfo::default());
        // hostile pages cannot crash the parser
        let junk = "<script type=\"application/ld+json\">{\"@type\":\"Product\",\"offers\":";
        let _ = parse_product(junk);
        let _ = parse_product("<meta content=\"x\" <meta <span itemprop=");
        let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
        let _ = parse_product(&format!(
            "<script type=\"application/ld+json\">{deep}</script>"
        ));
    }

    #[test]
    fn price_numbers_in_many_formats() {
        for (s, v) in [
            ("12.99", 12.99),
            ("12,99", 12.99),
            ("1.299,00", 1299.0),
            ("$1,299.50", 1299.5),
            ("1,299", 1299.0),
            ("1 299,90 Kč", 1299.9),
            ("49", 49.0),
        ] {
            assert_eq!(parse_price_str(s), Some(v), "{s}");
        }
        for s in ["", "abc", "0", "-", "99999999999"] {
            assert_eq!(parse_price_str(s), None, "{s}");
        }
    }

    fn item(target: f64, alerted: Option<f64>, stock: Option<bool>) -> WatchItem {
        WatchItem {
            id: 1,
            url: "https://example.com".into(),
            label: "x".into(),
            target_price: target,
            currency: "EUR".into(),
            last_price: None,
            in_stock: stock,
            last_checked: String::new(),
            last_error: String::new(),
            alerted_price: alerted,
        }
    }

    #[test]
    fn alerts_fire_once_per_drop_and_on_restock() {
        let it = item(50.0, None, None);
        assert_eq!(decide(&it, Some(60.0), None), (vec![], None));
        assert_eq!(
            decide(&it, Some(50.0), None),
            (vec![Alert::PriceDrop { price: 50.0 }], Some(50.0))
        );
        let it = item(50.0, Some(45.0), None);
        assert_eq!(decide(&it, Some(45.0), None).0, vec![]); // same price again: no repeat
        assert_eq!(
            decide(&it, Some(40.0), None).0,
            vec![Alert::PriceDrop { price: 40.0 }]
        ); // lower: alert again
        assert_eq!(decide(&it, Some(70.0), None), (vec![], None)); // above target: re-armed
                                                                   // stock only
        let it = item(0.0, None, Some(false));
        assert_eq!(
            decide(&it, Some(1.0), Some(true)).0,
            vec![Alert::BackInStock]
        );
        assert_eq!(
            decide(&item(0.0, None, Some(true)), Some(1.0), Some(true)).0,
            vec![]
        );
        assert_eq!(decide(&item(0.0, None, None), None, Some(true)).0, vec![]); // first sight is not "back"
    }

    #[test]
    fn urls_to_private_places_are_refused_when_adding() {
        let dir = std::env::temp_dir().join(format!("homepot-pw-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pw = PriceWatch::new_in(&dir);
        for bad in [
            "http://127.0.0.1/x",
            "http://localhost:8080/x",
            "http://192.168.0.5/x",
            "http://169.254.169.254/",
            "file:///etc/passwd",
            "ftp://a.example.com/x",
            "http://[::1]/",
            "http://10.0.0.1/",
            "http://user:pw@example.com/",
        ] {
            assert!(pw.add(bad, "x", 10.0, "EUR").is_err(), "{bad}");
        }
        assert!(pw
            .add("https://example.com/p", "Kettle", 30.0, "eur")
            .is_ok());
        assert!(pw.add("https://example.com/p", "Bad", -1.0, "EUR").is_err());
        assert!(pw
            .add("https://example.com/p", "Bad", 1.0, "euro!")
            .is_err());
        assert_eq!(pw.list()[0].currency, "EUR");
        // survives a restart
        assert_eq!(PriceWatch::new_in(&dir).list().len(), 1);
    }

    async fn page(body: &'static str) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b).await;
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn a_check_against_a_mock_shop_updates_the_item_and_alerts() {
        let dir = std::env::temp_dir().join(format!("homepot-pw-mock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let port = page(JSONLD_CHEAP).await;
        let pw = PriceWatch::new_in(&dir);
        pw.allow_private_for_test();
        let it = pw
            .add(
                &format!("http://127.0.0.1:{port}/kettle"),
                "Kettle",
                40.0,
                "",
            )
            .unwrap();
        let (item, alerts) = pw.check(it.id).await.unwrap();
        assert_eq!(item.last_price, Some(39.9));
        assert_eq!(item.currency, "EUR");
        assert_eq!(alerts, vec![Alert::PriceDrop { price: 39.9 }]);
        let (_, again) = pw.check(it.id).await.unwrap();
        assert!(again.is_empty());
        // a different currency than the item's is reported, not compared
        let it2 = pw
            .add(&format!("http://127.0.0.1:{port}/k2"), "K2", 40.0, "USD")
            .unwrap();
        let (item2, alerts2) = pw.check(it2.id).await.unwrap();
        assert!(alerts2.is_empty() && item2.last_error.contains("EUR"));
        // the real (private-refusing) policy fails on the same URL
        let strict = PriceWatch::new_in(&dir.join("strict"));
        assert!(strict
            .add(&format!("http://127.0.0.1:{port}/x"), "x", 1.0, "")
            .is_err());
    }

    const JSONLD_CHEAP: &str = r#"<script type="application/ld+json">{"@type":"Product","offers":{"price":"39.90","priceCurrency":"EUR","availability":"https://schema.org/InStock"}}</script>"#;
}
