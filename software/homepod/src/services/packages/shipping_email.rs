//! Recognising shipping emails and pulling carrier, tracking number, label and status out of them.

use super::status::status_from_text;
use super::tracking::{carrier_hint, find_tracking};
use crate::bus::PackageStatus;

const MAX_LABEL_CHARS: usize = 48;

/// What a shipping email says about one parcel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub carrier: String,
    pub tracking: String,
    pub label: String,
    pub status: PackageStatus,
}
pub(super) fn clip_label(s: &str) -> String {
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
