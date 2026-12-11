//! Tests of `quickcard`.

use super::*;
use chrono::{TimeZone, Timelike};
use clock::parse_clock;
use zones::{local_in, zone};

fn utc(y: i32, m: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, mi, 0).unwrap()
}
fn ev(s: &str) -> Card {
    evaluate(s, utc(2026, 12, 9, 12, 0)).unwrap_or_else(|e| panic!("{s}: {e}"))
}

#[test]
fn arithmetic_has_precedence_and_brackets() {
    for (q, want) in [
        ("2 + 3 * 4", 14.0),
        ("(2 + 3) * 4", 20.0),
        ("2 ^ 3 ^ 2", 512.0),
        ("-3 + 5", 2.0),
        ("10 / 4", 2.5),
        ("2 * -3", -6.0),
        ("sqrt(16) + 1", 5.0),
        ("7 x 6", 42.0),
        ("1,5 * 2", 3.0),
        ("1,000 + 1", 1001.0),
        ("12 plus 30 minus 2", 40.0),
        ("9 divided by 3", 3.0),
        ("5 squared", 25.0),
        ("10 - 2 - 3", 5.0),
        ("100 / 5 / 2", 10.0),
    ] {
        assert!((calc(q).unwrap() - want).abs() < 1e-9, "{q}");
    }
    assert_eq!(
        ev("what is 3 * (4 + 5)?").lines,
        vec!["3 * (4 + 5) = 27".to_string()]
    );
    assert!(calc("1 / 0").is_err());
    assert!(calc("2 +").is_err());
    assert!(calc("(2").is_err());
    assert!(calc("2 ) 3").is_err());
    assert!(calc("rm -rf /").is_err());
    assert!(calc("10 ^ 1000").is_err());
    assert!(calc(&"(".repeat(100)).is_err());
    assert!(calc("sqrt(-1)").is_err());
}

#[test]
fn percentages() {
    assert_eq!(calc("15% of 80").unwrap(), 12.0);
    assert_eq!(calc("15 percent of 80").unwrap(), 12.0);
    assert_eq!(calc("80 + 15%").unwrap(), 92.0);
    assert_eq!(calc("200 - 10%").unwrap(), 180.0);
    assert_eq!(calc("50%").unwrap(), 0.5);
    assert_eq!(calc("200 * 10%").unwrap(), 20.0);
}

#[test]
fn unit_conversions() {
    let near = |s: &str, want: f64| {
        let l = ev(s).lines[0].clone();
        let v: f64 = l
            .split(" = ")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!((v - want).abs() / want.abs().max(1.0) < 1e-4, "{s}: {l}");
    };
    near("5 miles to km", 8.04672);
    near("100 km/h to mph", 62.1371);
    near("72 f in c", 22.2222);
    near("0 c to f", 32.0);
    near("0 c to k", 273.15);
    near("-40 f to c", -40.0);
    near("2 gb to mb", 2000.0);
    near("1 gib to mib", 1024.0);
    near("2 liters to gallons", 0.528344);
    near("1 cup to ml", 236.588);
    near("180 lb to kg", 81.6466);
    near("6 feet to cm", 182.88);
    near("10 in in cm", 25.4);
    near("what is 5 kg in pounds", 11.0231);
    assert!(evaluate("5 kg to km", Utc::now()).is_err());
    assert!(evaluate("5 flurbs to km", Utc::now()).is_err());
}

#[test]
fn daylight_saving_rules() {
    // Madrid: +1 in winter, +2 in summer
    assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 1, 15, 12, 0)), 60);
    assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 7, 15, 12, 0)), 120);
    // EU switch: last Sunday of March 2026 = 29th, 01:00 UTC
    assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 3, 29, 0, 59)), 60);
    assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 3, 29, 1, 0)), 120);
    assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 10, 25, 0, 59)), 120);
    assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 10, 25, 1, 0)), 60);
    // New York: second Sunday of March 2026 = 8th, 02:00 EST = 07:00 UTC; first Sunday of November = 1st, 02:00 EDT = 06:00 UTC
    assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 3, 8, 6, 59)), -300);
    assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 3, 8, 7, 0)), -240);
    assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 11, 1, 5, 59)), -240);
    assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 11, 1, 6, 0)), -300);
    // Sydney (southern): daylight time in January, not in July
    assert_eq!(offset_minutes(600, Dst::Au, utc(2026, 1, 15, 0, 0)), 660);
    assert_eq!(offset_minutes(600, Dst::Au, utc(2026, 7, 15, 0, 0)), 600);
    assert_eq!(offset_minutes(600, Dst::Au, utc(2026, 12, 9, 0, 0)), 660);
    assert_eq!(offset_minutes(720, Dst::Nz, utc(2026, 1, 15, 0, 0)), 780);
    assert_eq!(offset_minutes(720, Dst::Nz, utc(2026, 7, 15, 0, 0)), 720);
    assert_eq!(offset_minutes(540, Dst::None, utc(2026, 7, 15, 0, 0)), 540);
}

#[test]
fn time_zone_questions() {
    let c = ev("what time is it in Tokyo?");
    assert_eq!(c.title, "Time in Tokyo");
    assert!(
        c.lines[0].starts_with("21:00, Wednesday 9 December"),
        "{:?}",
        c.lines
    );
    // 3pm New York (EST in December, UTC-5) = 21:00 Madrid (UTC+1)
    let c = ev("3pm in New York to Madrid");
    assert!(
        c.lines[0].starts_with("15:00 in New York = 21:00 in Madrid"),
        "{:?}",
        c.lines
    );
    let c = ev("10:30 pm london to tokyo");
    assert!(
        c.lines[0].contains("07:30 (next day) in Tokyo"),
        "{:?}",
        c.lines
    );
    let c = ev("9am tokyo to los angeles");
    assert!(
        c.lines[0].contains("16:00 (previous day) in Los Angeles"),
        "{:?}",
        c.lines
    );
    // summer: the same question gives a different answer
    let c = evaluate("3pm new york to madrid", utc(2026, 7, 9, 12, 0)).unwrap();
    assert!(c.lines[0].contains("21:00 in Madrid"), "{:?}", c.lines); // both on summer time: still 6 hours
    let c = evaluate("3pm new york to london", utc(2026, 3, 15, 12, 0)).unwrap(); // US already on DST, UK not yet
    assert!(c.lines[0].contains("19:00 in London"), "{:?}", c.lines);
    assert!(evaluate("time in atlantis", Utc::now()).is_err());
    assert_eq!(parse_clock("3pm rest"), Some((15, 0, " rest")));
    assert_eq!(parse_clock("12 am x"), Some((0, 0, " x")));
    assert_eq!(parse_clock("15:30 x"), Some((15, 30, " x")));
    assert_eq!(parse_clock("12 x"), None);
    assert_eq!(parse_clock("25:00"), None);
    let tokyo = local_in(zone("tokyo").unwrap(), utc(2026, 1, 1, 0, 0));
    assert_eq!((tokyo.hour(), tokyo.minute()), (9, 0));
}

#[test]
fn input_limits_and_formatting() {
    assert!(evaluate("", Utc::now()).is_err());
    assert!(evaluate(&"1+".repeat(200), Utc::now()).is_err());
    assert_eq!(fmt(62.13711922), "62.13712");
    assert_eq!(fmt(1.0 / 3.0), "0.3333333");
    assert_eq!(fmt(12.0), "12");
    assert_eq!(fmt(1_234_567.0), "1234567");
    assert_eq!(fmt(0.0), "0");
    assert_eq!(ev("0.1 + 0.2").lines[0], "0.1 + 0.2 = 0.3");
}
