//! Tests of `packages`.

use super::*;
use crate::bus::{Bus, Command, Event, PackageStatus};
use serde_json::Value;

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
    let dir = std::env::temp_dir().join(format!("homepod-packages-{}", std::process::id()));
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
    assert!(matches!(commands.try_recv(), Ok(Command::Speak(s)) if s.contains("out for delivery")));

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
