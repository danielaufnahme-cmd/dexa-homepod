//! Tests of `calendar`.

use chrono::{NaiveDate, Utc};

use super::xml::{
    extract_nested_href, extract_xml_elements, has_calendar_resourcetype, supports_vevent,
};
use super::*;

const SAMPLE_ICS: &str = "\
BEGIN:VCALENDAR\r
VERSION:2.0\r
PRODID:-//Geonix//Test//EN\r
BEGIN:VEVENT\r
UID:ev-1@cloud.example.com\r
DTSTART;TZID=Europe/Prague:20261207T093000\r
DTEND;TZID=Europe/Prague:20261207T103000\r
SUMMARY:Team Standup\\, Engineering\r
 And Product Sync\r
LOCATION:Room 4B\\; Floor 2\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:ev-2@cloud.example.com\r
DTSTART;VALUE=DATE:20261208\r
DTEND;VALUE=DATE:20261209\r
SUMMARY:Dentist Appointment\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:ev-3@cloud.example.com\r
DTSTART:20261210T180000Z\r
DTEND:20261210T190000Z\r
SUMMARY:Dinner with friends\r
END:VEVENT\r
END:VCALENDAR\r
";

#[test]
fn parses_folded_multiline_ics_and_filters() {
    let events = parse_ics(SAMPLE_ICS);
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].uid, "ev-1@cloud.example.com");
    assert_eq!(
        events[0].summary,
        "Team Standup, EngineeringAnd Product Sync"
    );
    assert_eq!(events[0].location, "Room 4B; Floor 2");
    assert!(!events[0].all_day);

    assert_eq!(events[1].summary, "Dentist Appointment");
    assert!(events[1].all_day);

    let d0 = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let today = filter_events(events.clone(), CalendarRange::Today, d0);
    assert_eq!(today.len(), 1);
    assert_eq!(
        today[0].summary,
        "Team Standup, EngineeringAnd Product Sync"
    );

    let tomorrow = filter_events(events.clone(), CalendarRange::Tomorrow, d0);
    assert_eq!(tomorrow.len(), 1);
    assert_eq!(tomorrow[0].summary, "Dentist Appointment");

    let week = filter_events(events, CalendarRange::Week, d0);
    assert_eq!(week.len(), 3);
}

#[test]
fn format_vevent_ics_and_parser_round_trip() {
    let ics = format_vevent_ics(
        "homepod-test-1@dexa.local",
        "Coffee, Sync; Planning",
        "2026-12-09T14:30:00Z",
        Some("2026-12-09T15:30:00Z"),
        "Kitchen, 2nd Floor",
        "Bring notes\nDiscuss roadmap",
    )
    .unwrap();

    assert!(ics.contains("BEGIN:VCALENDAR\r\n"));
    assert!(ics.contains("BEGIN:VEVENT\r\n"));
    assert!(ics.contains("END:VEVENT\r\n"));

    let parsed = parse_ics(&ics);
    assert_eq!(parsed.len(), 1);
    let ev = &parsed[0];
    assert_eq!(ev.uid, "homepod-test-1@dexa.local");
    assert_eq!(ev.summary, "Coffee, Sync; Planning");
    assert_eq!(ev.location, "Kitchen, 2nd Floor");
    assert_eq!(ev.description, "Bring notes\nDiscuss roadmap");
    assert!(!ev.all_day);
    assert_eq!(
        ev.start
            .with_timezone(&Utc)
            .format("%Y%m%dT%H%M%SZ")
            .to_string(),
        "20261209T143000Z"
    );
    assert_eq!(
        ev.end
            .unwrap()
            .with_timezone(&Utc)
            .format("%Y%m%dT%H%M%SZ")
            .to_string(),
        "20261209T153000Z"
    );

    // All-day round-trip
    let all_day_ics = format_vevent_ics(
        "homepod-allday@dexa.local",
        "Holiday",
        "2026-12-25",
        None,
        "",
        "",
    )
    .unwrap();
    let parsed_ad = parse_ics(&all_day_ics);
    assert_eq!(parsed_ad.len(), 1);
    assert!(parsed_ad[0].all_day);
    assert_eq!(parsed_ad[0].summary, "Holiday");
    assert_eq!(
        parsed_ad[0].start.date_naive(),
        NaiveDate::from_ymd_opt(2026, 12, 25).unwrap()
    );
}

#[test]
fn caldav_xml_discovery_helpers() {
    let propfind_xml = r#"<?xml version="1.0"?>
    <d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/remote.php/dav/</d:href>
        <d:propstat>
          <d:prop>
            <d:current-user-principal><d:href>/remote.php/dav/principals/users/alice/</d:href></d:current-user-principal>
          </d:prop>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let p = extract_nested_href(
        propfind_xml,
        "current-user-principal",
        "https://cloud.example.com/remote.php/dav",
    )
    .unwrap();
    assert_eq!(
        p,
        "https://cloud.example.com/remote.php/dav/principals/users/alice/"
    );

    let col_xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/remote.php/dav/calendars/alice/personal/</d:href>
        <d:propstat><d:prop>
          <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
          <cal:supported-calendar-component-set><cal:comp name="VEVENT"/></cal:supported-calendar-component-set>
        </d:prop></d:propstat>
      </d:response>
      <d:response>
        <d:href>/remote.php/dav/calendars/alice/tasks/</d:href>
        <d:propstat><d:prop>
          <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
          <cal:supported-calendar-component-set><cal:comp name="VTODO"/></cal:supported-calendar-component-set>
        </d:prop></d:propstat>
      </d:response>
    </d:multistatus>"#;

    let resps = extract_xml_elements(col_xml, "response");
    assert_eq!(resps.len(), 2);
    assert!(has_calendar_resourcetype(&resps[0]) && supports_vevent(&resps[0]));
    assert!(has_calendar_resourcetype(&resps[1]) && !supports_vevent(&resps[1]));
}

#[tokio::test]
async fn no_url_means_not_set_up_not_an_error_to_report() {
    let cfg = Config::default();
    assert!(!is_configured(&cfg));
    assert_eq!(
        CalendarConfig::default().url,
        "",
        "no built-in calendar server"
    );
    let e = fetch_events(&cfg, CalendarRange::Today).await.unwrap_err();
    assert!(is_not_configured(&e), "{e:#}");
    assert!(e.to_string().contains("[calendar] url"), "{e}");
    let e = create_event(&cfg, "Dentist", "2026-12-12T10:00:00", None, "", "")
        .await
        .unwrap_err();
    assert!(is_not_configured(&e), "{e:#}");
    let e = delete_event(&cfg, "some-uid").await.unwrap_err();
    assert!(is_not_configured(&e), "{e:#}");
    let blank = Config::from_toml_str("[calendar]\nurl = \"   \"\n").unwrap();
    assert!(!is_configured(&blank));
    let set =
        Config::from_toml_str("[calendar]\nurl = \"https://cloud.example.com/remote.php/dav\"\n")
            .unwrap();
    assert!(is_configured(&set));
}
