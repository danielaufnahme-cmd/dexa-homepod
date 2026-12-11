//! Reading the calendar: direct `.ics` feeds and CalDAV `calendar-query` reports.

use super::discovery::discover_calendars;
use super::ics_read::{filter_events, parse_ics};
use super::xml::unescape_xml;
use super::{CalendarConfig, CalendarEvent, CalendarRange, NotConfigured};
use crate::config::Config;
use anyhow::{Context, Result};
use chrono::Local;

pub(super) fn build_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?)
}

pub(super) fn apply_auth(
    req: reqwest::RequestBuilder,
    user: &str,
    pass: &str,
) -> reqwest::RequestBuilder {
    if !user.is_empty() && !pass.is_empty() {
        req.basic_auth(user, Some(pass))
    } else {
        req
    }
}

pub(super) fn is_direct_ics_url(url: &str) -> bool {
    let path_part = url.split('?').next().unwrap_or(url).trim();
    path_part.to_ascii_lowercase().ends_with(".ics")
}

pub async fn fetch_events(config: &Config, range: CalendarRange) -> Result<Vec<CalendarEvent>> {
    let cal: CalendarConfig = config.section("calendar");
    let raw_url = cal.url.trim();
    if raw_url.is_empty() {
        return Err(NotConfigured.into());
    }
    let password = config.secret("CALENDAR_PASSWORD").unwrap_or_default();
    let client = build_client()?;

    let ics_text = if is_direct_ics_url(raw_url) {
        fetch_ics_or_report(&client, raw_url, &cal.username, &password).await?
    } else {
        // Standard CalDAV discovery for `/dav` / `/dav/` / Thunderbird CalDAV roots.
        match discover_calendars(&client, raw_url, &cal.username, &password).await {
            Ok(collections) if !collections.is_empty() => {
                let mut combined = String::from("BEGIN:VCALENDAR\n");
                let mut fetched_any = false;
                for col_url in &collections {
                    if let Ok(part) =
                        fetch_caldav_report(&client, col_url, &cal.username, &password).await
                    {
                        combined.push_str(&part);
                        combined.push('\n');
                        fetched_any = true;
                    }
                }
                combined.push_str("END:VCALENDAR\n");
                if fetched_any {
                    combined
                } else {
                    fetch_ics_or_report(&client, raw_url, &cal.username, &password).await?
                }
            }
            _ => fetch_ics_or_report(&client, raw_url, &cal.username, &password).await?,
        }
    };

    let all = parse_ics(&ics_text);
    Ok(filter_events(all, range, Local::now().date_naive()))
}

pub(super) async fn fetch_ics_or_report(
    client: &reqwest::Client,
    url: &str,
    user: &str,
    pass: &str,
) -> Result<String> {
    let resp = apply_auth(client.get(url), user, pass)
        .send()
        .await
        .context("fetch calendar feed")?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();

    if status.is_success() && body.contains("BEGIN:VCALENDAR") {
        return Ok(body);
    }

    // Fallback: Nextcloud/SabreDAV `?export` or CalDAV REPORT `calendar-query`.
    let export_url = if url.contains('?') {
        format!("{url}&export")
    } else {
        format!("{url}?export")
    };
    let resp2 = apply_auth(client.get(&export_url), user, pass)
        .send()
        .await?;
    let body2 = resp2.text().await.unwrap_or_default();
    if body2.contains("BEGIN:VCALENDAR") {
        return Ok(body2);
    }

    fetch_caldav_report(client, url, user, pass).await
}

pub(super) async fn fetch_caldav_report(
    client: &reqwest::Client,
    url: &str,
    user: &str,
    pass: &str,
) -> Result<String> {
    let report_body = r#"<?xml version="1.0" encoding="utf-8" ?>
<C:calendar-query xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:prop><D:getetag/><C:calendar-data/></D:prop>
  <C:filter><C:comp-filter name="VCALENDAR"><C:comp-filter name="VEVENT"/></C:comp-filter></C:filter>
</C:calendar-query>"#;
    let method = reqwest::Method::from_bytes(b"REPORT")?;
    let req = apply_auth(
        client
            .request(method, url)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(report_body),
        user,
        pass,
    );
    let resp = req.send().await.context("CalDAV REPORT request")?;
    if !resp.status().is_success() {
        anyhow::bail!("Calendar server returned HTTP {}", resp.status());
    }
    let xml = resp.text().await?;
    // Extract all <calendar-data> blocks into one VCALENDAR stream.
    let mut combined = String::from("BEGIN:VCALENDAR\n");
    let mut rest = xml.as_str();
    while let Some(start) = rest.find("BEGIN:VEVENT") {
        let after = &rest[start..];
        if let Some(end) = after.find("END:VEVENT") {
            let block = &after[..end + "END:VEVENT".len()];
            combined.push_str(&unescape_xml(block));
            combined.push('\n');
            rest = &after[end + "END:VEVENT".len()..];
        } else {
            break;
        }
    }
    combined.push_str("END:VCALENDAR\n");
    Ok(combined)
}
