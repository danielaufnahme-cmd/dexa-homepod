//! Time-zone table with EU, US, Australian and New Zealand daylight-saving rules for the quick card.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dst {
    None,
    Eu,
    Us,
    Au,
    Nz,
}

pub(super) struct Zone {
    names: &'static [&'static str],
    pub(super) display: &'static str,
    std_min: i32,
    dst: Dst,
}

const fn z(names: &'static [&'static str], display: &'static str, std_min: i32, dst: Dst) -> Zone {
    Zone {
        names,
        display,
        std_min,
        dst,
    }
}

const ZONES: &[Zone] = &[
    z(&["utc", "gmt", "zulu"], "UTC", 0, Dst::None),
    z(
        &[
            "london",
            "uk",
            "britain",
            "england",
            "bst",
            "edinburgh",
            "glasgow",
        ],
        "London",
        0,
        Dst::Eu,
    ),
    z(&["dublin", "ireland"], "Dublin", 0, Dst::Eu),
    z(&["lisbon", "portugal"], "Lisbon", 0, Dst::Eu),
    z(
        &[
            "madrid",
            "barcelona",
            "spain",
            "valencia",
            "seville",
            "malaga",
            "málaga",
            "bilbao",
        ],
        "Madrid",
        60,
        Dst::Eu,
    ),
    z(&["paris", "france"], "Paris", 60, Dst::Eu),
    z(
        &[
            "berlin",
            "germany",
            "munich",
            "hamburg",
            "frankfurt",
            "cet",
            "cest",
        ],
        "Berlin",
        60,
        Dst::Eu,
    ),
    z(&["rome", "italy", "milan"], "Rome", 60, Dst::Eu),
    z(&["amsterdam", "netherlands"], "Amsterdam", 60, Dst::Eu),
    z(&["brussels", "belgium"], "Brussels", 60, Dst::Eu),
    z(&["vienna", "austria"], "Vienna", 60, Dst::Eu),
    z(
        &["prague", "czechia", "czech republic", "praha", "brno"],
        "Prague",
        60,
        Dst::Eu,
    ),
    z(&["warsaw", "poland"], "Warsaw", 60, Dst::Eu),
    z(
        &["zurich", "zürich", "switzerland", "geneva"],
        "Zurich",
        60,
        Dst::Eu,
    ),
    z(&["stockholm", "sweden"], "Stockholm", 60, Dst::Eu),
    z(&["oslo", "norway"], "Oslo", 60, Dst::Eu),
    z(&["copenhagen", "denmark"], "Copenhagen", 60, Dst::Eu),
    z(&["budapest", "hungary"], "Budapest", 60, Dst::Eu),
    z(&["athens", "greece", "eet", "eest"], "Athens", 120, Dst::Eu),
    z(&["helsinki", "finland"], "Helsinki", 120, Dst::Eu),
    z(&["kyiv", "kiev", "ukraine"], "Kyiv", 120, Dst::Eu),
    z(&["bucharest", "romania"], "Bucharest", 120, Dst::Eu),
    z(
        &["istanbul", "turkey", "ankara"],
        "Istanbul",
        180,
        Dst::None,
    ),
    z(&["moscow", "russia"], "Moscow", 180, Dst::None),
    z(&["nairobi", "kenya"], "Nairobi", 180, Dst::None),
    z(
        &["johannesburg", "south africa", "cape town"],
        "Johannesburg",
        120,
        Dst::None,
    ),
    z(&["lagos", "nigeria"], "Lagos", 60, Dst::None),
    z(&["dubai", "abu dhabi", "uae"], "Dubai", 240, Dst::None),
    z(&["karachi", "pakistan"], "Karachi", 300, Dst::None),
    z(
        &[
            "delhi",
            "new delhi",
            "mumbai",
            "india",
            "bangalore",
            "kolkata",
            "ist",
        ],
        "Delhi",
        330,
        Dst::None,
    ),
    z(&["dhaka", "bangladesh"], "Dhaka", 360, Dst::None),
    z(
        &["bangkok", "thailand", "jakarta", "hanoi", "vietnam"],
        "Bangkok",
        420,
        Dst::None,
    ),
    z(
        &[
            "singapore",
            "hong kong",
            "beijing",
            "shanghai",
            "china",
            "manila",
            "taipei",
            "kuala lumpur",
            "perth",
        ],
        "Singapore",
        480,
        Dst::None,
    ),
    z(
        &["tokyo", "japan", "osaka", "seoul", "korea", "jst"],
        "Tokyo",
        540,
        Dst::None,
    ),
    z(
        &["sydney", "melbourne", "canberra", "australia"],
        "Sydney",
        600,
        Dst::Au,
    ),
    z(&["brisbane"], "Brisbane", 600, Dst::None),
    z(
        &["auckland", "new zealand", "wellington"],
        "Auckland",
        720,
        Dst::Nz,
    ),
    z(
        &[
            "new york",
            "nyc",
            "washington",
            "boston",
            "miami",
            "atlanta",
            "toronto",
            "montreal",
            "est",
            "edt",
            "eastern",
        ],
        "New York",
        -300,
        Dst::Us,
    ),
    z(
        &[
            "chicago", "dallas", "houston", "austin", "cst", "cdt", "central",
        ],
        "Chicago",
        -360,
        Dst::Us,
    ),
    z(&["mexico city", "mexico"], "Mexico City", -360, Dst::None),
    z(
        &["denver", "salt lake city", "mst", "mdt", "mountain"],
        "Denver",
        -420,
        Dst::Us,
    ),
    z(&["phoenix", "arizona"], "Phoenix", -420, Dst::None),
    z(
        &[
            "los angeles",
            "san francisco",
            "seattle",
            "vancouver",
            "california",
            "san diego",
            "las vegas",
            "portland",
            "pst",
            "pdt",
            "pacific",
            "la",
        ],
        "Los Angeles",
        -480,
        Dst::Us,
    ),
    z(&["anchorage", "alaska"], "Anchorage", -540, Dst::Us),
    z(&["honolulu", "hawaii"], "Honolulu", -600, Dst::None),
    z(
        &[
            "sao paulo",
            "são paulo",
            "rio",
            "rio de janeiro",
            "brazil",
            "brasilia",
        ],
        "São Paulo",
        -180,
        Dst::None,
    ),
    z(
        &["buenos aires", "argentina"],
        "Buenos Aires",
        -180,
        Dst::None,
    ),
    z(
        &["bogota", "bogotá", "colombia", "lima", "peru"],
        "Bogotá",
        -300,
        Dst::None,
    ),
];

pub(super) fn zone(name: &str) -> Option<&'static Zone> {
    let n = name.trim().trim_start_matches("the ").trim();
    ZONES.iter().find(|z| z.names.contains(&n))
}

fn nth_weekday(year: i32, month: u32, wd: Weekday, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let shift =
        (7 + wd.num_days_from_monday() as i64 - first.weekday().num_days_from_monday() as i64) % 7;
    first + Duration::days(shift + 7 * (n as i64 - 1))
}

fn last_weekday(year: i32, month: u32, wd: Weekday) -> NaiveDate {
    let next_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .unwrap();
    let last = next_first - Duration::days(1);
    last - Duration::days(
        (7 + last.weekday().num_days_from_monday() as i64 - wd.num_days_from_monday() as i64) % 7,
    )
}

fn at_utc(d: NaiveDate, h: u32, local_offset_min: i32) -> DateTime<Utc> {
    Utc.from_utc_datetime(&d.and_time(NaiveTime::from_hms_opt(h, 0, 0).unwrap()))
        - Duration::minutes(local_offset_min as i64)
}

/// Offset from UTC in minutes of `zone` at the moment `utc`.
pub fn offset_minutes(zone_std_min: i32, rule: Dst, utc: DateTime<Utc>) -> i32 {
    let y = utc.year();
    let dst = match rule {
        Dst::None => false,
        // last Sunday of March 01:00 UTC to last Sunday of October 01:00 UTC
        Dst::Eu => {
            utc >= at_utc(last_weekday(y, 3, Weekday::Sun), 1, 0)
                && utc < at_utc(last_weekday(y, 10, Weekday::Sun), 1, 0)
        }
        // second Sunday of March 02:00 local standard to first Sunday of November 02:00 local daylight
        Dst::Us => {
            utc >= at_utc(nth_weekday(y, 3, Weekday::Sun, 2), 2, zone_std_min)
                && utc < at_utc(nth_weekday(y, 11, Weekday::Sun, 1), 2, zone_std_min + 60)
        }
        // southern hemisphere: DST from first Sunday of October 02:00 standard until first Sunday of April 03:00 daylight
        Dst::Au => {
            utc >= at_utc(nth_weekday(y, 10, Weekday::Sun, 1), 2, zone_std_min)
                || utc < at_utc(nth_weekday(y, 4, Weekday::Sun, 1), 3, zone_std_min + 60)
        }
        // from the last Sunday of September 02:00 standard until the first Sunday of April 03:00 daylight
        Dst::Nz => {
            utc >= at_utc(last_weekday(y, 9, Weekday::Sun), 2, zone_std_min)
                || utc < at_utc(nth_weekday(y, 4, Weekday::Sun, 1), 3, zone_std_min + 60)
        }
    };
    zone_std_min + if dst { 60 } else { 0 }
}

fn zone_offset(z: &Zone, utc: DateTime<Utc>) -> i32 {
    offset_minutes(z.std_min, z.dst, utc)
}

pub(super) fn local_in(z: &Zone, utc: DateTime<Utc>) -> chrono::NaiveDateTime {
    (utc + Duration::minutes(zone_offset(z, utc) as i64)).naive_utc()
}

/// The UTC instant when the wall clock of `z` shows `local`.
pub(super) fn to_utc(z: &Zone, local: chrono::NaiveDateTime) -> DateTime<Utc> {
    let guess = Utc.from_utc_datetime(&local) - Duration::minutes(z.std_min as i64);
    Utc.from_utc_datetime(&local) - Duration::minutes(zone_offset(z, guess) as i64)
}

pub(super) fn utc_label(z: &Zone, utc: DateTime<Utc>) -> String {
    let o = zone_offset(z, utc);
    format!(
        "UTC{}{:02}:{:02}",
        if o < 0 { '-' } else { '+' },
        o.abs() / 60,
        o.abs() % 60
    )
}
