use chrono::Local;
use chrono::TimeZone;

use crate::services::slides::{MarketSnapshot, QuoteRow};

use super::demo::demo_markets;
use super::format::{
    format_change, format_job_duration, format_price, format_when, hex_color, spark_path,
};
use super::markets::{markets_note, quote_row};

#[test]
fn small_formatters() {
    assert_eq!(format_job_duration(850), "850 ms");
    assert_eq!(format_job_duration(42_300), "42 s");
    assert_eq!(format_job_duration(252_000), "4m 12s");
    assert_eq!(format_job_duration(3_780_000), "1h 03m");
    assert_eq!(format_price(68_412.3, false), "68,412");
    assert_eq!(format_price(181.5, false), "181.50");
    assert_eq!(format_price(1234.5, false), "1,234.50");
    assert_eq!(format_price(0.4321, false), "0.4321");
    assert_eq!(format_price(25.031, true), "25.0310");
    assert_eq!(format_change(1.2449), "+1.24%");
    assert_eq!(format_change(-0.53), "-0.53%");
    assert_eq!(format_change(0.001), "0.00%");
    assert_eq!(hex_color("#ff0080"), slint::Color::from_rgb_u8(255, 0, 128));
    assert_eq!(
        hex_color("nope"),
        slint::Color::from_rgb_u8(0xd9, 0x9b, 0x5e)
    );
}

#[test]
fn when_text_and_sparkline() {
    let now = Local.with_ymd_and_hms(2026, 12, 9, 15, 0, 0).unwrap();
    assert_eq!(
        format_when(now - chrono::Duration::minutes(5), now),
        "14:55"
    );
    assert_eq!(
        format_when(now - chrono::Duration::days(1), now),
        "Yesterday 15:00"
    );
    assert_eq!(
        format_when(now - chrono::Duration::days(3), now),
        "Sun 15:00"
    );
    assert_eq!(format_when(now - chrono::Duration::days(20), now), "Nov 19");
    assert_eq!(spark_path(&[1.0]), "");
    assert_eq!(
        spark_path(&[2.0, 2.0, 2.0]),
        "M 0.0 15.0 L 50.0 15.0 L 100.0 15.0"
    );
    assert_eq!(spark_path(&[0.0, 1.0]), "M 0.0 28.0 L 100.0 2.0");
}

#[test]
fn quote_rows_and_note() {
    let now = Local.with_ymd_and_hms(2026, 12, 9, 15, 0, 0).unwrap();
    let never = QuoteRow {
        symbol: "TSLA".into(),
        ..Default::default()
    };
    let r = quote_row(&never, false, now);
    assert!(!r.has_data);
    assert_eq!((r.name.as_str(), r.price.as_str()), ("TSLA", ""));
    let snap = demo_markets(now);
    let r = quote_row(&snap.stocks[0], false, now);
    assert!(r.has_data && r.up && !r.flat);
    assert_eq!((r.price.as_str(), r.change.as_str()), ("181.50", "+3.12%"));
    assert!(quote_row(&snap.stocks[3], false, now).flat);
    assert_eq!(markets_note(&snap, now), "Updated 14:57");
    assert_eq!(
        markets_note(
            &MarketSnapshot {
                stale: true,
                ..snap.clone()
            },
            now
        ),
        "Offline · values from 14:57"
    );
    assert_eq!(
        markets_note(&MarketSnapshot::default(), now),
        "Waiting for quotes"
    );
}
