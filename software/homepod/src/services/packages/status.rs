//! Parcel status: words in email text, carrier JSON answers, voice/panel status words and the "never go backwards" rule.

use serde_json::Value;

use crate::bus::PackageStatus;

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

pub(super) fn rank(s: PackageStatus) -> u8 {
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
                    if best.is_none_or(|b| rank(found) > rank(b)) {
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
