//! One-line summaries of the parcel list (badge headline, spoken list) and the public tracking link.

use chrono::Local;

use super::tracking::carrier_of_number;
use crate::bus::{PackageItem, PackageStatus};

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
