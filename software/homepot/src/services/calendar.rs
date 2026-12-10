//! ICS / CalDAV calendar reader & writer with RFC 5545 VEVENT serialization,
//! CalDAV PROPFIND discovery (`current-user-principal` -> `calendar-home-set` -> calendar),
//! REPORT `calendar-query`, PUT create/update, and DELETE.

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::Deserialize;
use url::Url;

use crate::config::Config;

static UID_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CalendarConfig {
    pub url: String,
    pub username: String,
    pub calendar_model: String,
}

impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            // No built-in server: the calendar stays off until `[calendar] url` is set.
            url: String::new(),
            username: String::new(),
            calendar_model: "claude-sonnet-5-5".to_string(),
        }
    }
}

/// The calendar has no address yet (`[calendar] url` is empty). Not a failure: callers show or say a plain
/// "not set up" instead of an error. Test with `is_not_configured`.
#[derive(Debug)]
pub struct NotConfigured;

impl std::fmt::Display for NotConfigured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "No calendar is set up yet. Add its address under [calendar] url in config.toml.",
        )
    }
}
impl std::error::Error for NotConfigured {}

/// True when `e` is the "no calendar set up" answer.
pub fn is_not_configured(e: &anyhow::Error) -> bool {
    e.downcast_ref::<NotConfigured>().is_some()
}

/// Is a calendar address set?
pub fn is_configured(config: &Config) -> bool {
    !config
        .section::<CalendarConfig>("calendar")
        .url
        .trim()
        .is_empty()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarRange {
    Today,
    Tomorrow,
    Week,
    /// Today and the next `n` days (exam look-ahead of the class recorder).
    Days(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub uid: String,
    pub summary: String,
    pub start: DateTime<Local>,
    pub end: Option<DateTime<Local>>,
    pub all_day: bool,
    pub location: String,
    pub description: String,
}

fn build_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?)
}

fn apply_auth(req: reqwest::RequestBuilder, user: &str, pass: &str) -> reqwest::RequestBuilder {
    if !user.is_empty() && !pass.is_empty() {
        req.basic_auth(user, Some(pass))
    } else {
        req
    }
}

fn is_direct_ics_url(url: &str) -> bool {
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

async fn fetch_ics_or_report(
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

async fn propfind(
    client: &reqwest::Client,
    url: &str,
    depth: &str,
    body: &str,
    user: &str,
    pass: &str,
) -> Result<String> {
    let method = reqwest::Method::from_bytes(b"PROPFIND")?;
    let req = apply_auth(
        client
            .request(method, url)
            .header("Depth", depth)
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(body.to_string()),
        user,
        pass,
    );
    let resp = req.send().await.context("CalDAV PROPFIND request")?;
    if !resp.status().is_success() {
        anyhow::bail!("CalDAV PROPFIND {url} returned HTTP {}", resp.status());
    }
    Ok(resp.text().await?)
}

/// Discover VEVENT-capable CalDAV calendar collection URLs via standard PROPFIND flow:
/// root -> `current-user-principal` -> `calendar-home-set` -> Depth:1 calendar collections.
pub async fn discover_calendars(
    client: &reqwest::Client,
    root_url: &str,
    user: &str,
    pass: &str,
) -> Result<Vec<String>> {
    let root_propfind = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:prop>
    <D:resourcetype/>
    <D:current-user-principal/>
    <C:calendar-home-set/>
  </D:prop>
</D:propfind>"#;

    let xml = propfind(client, root_url, "0", root_propfind, user, pass).await?;
    let responses = extract_xml_elements(&xml, "response");
    for r in &responses {
        if has_calendar_resourcetype(r) && supports_vevent(r) {
            return Ok(vec![ensure_trailing_slash(root_url)]);
        }
    }

    let home_url = if let Some(h) = extract_nested_href(&xml, "calendar-home-set", root_url) {
        h
    } else if let Some(principal_url) =
        extract_nested_href(&xml, "current-user-principal", root_url)
    {
        let home_propfind = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:prop>
    <C:calendar-home-set/>
  </D:prop>
</D:propfind>"#;
        let pxml = propfind(client, &principal_url, "0", home_propfind, user, pass).await?;
        extract_nested_href(&pxml, "calendar-home-set", &principal_url)
            .ok_or_else(|| anyhow::anyhow!("CalDAV principal has no calendar-home-set"))?
    } else {
        anyhow::bail!("CalDAV root returned neither calendar-home-set nor current-user-principal");
    };

    let list_propfind = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:prop>
    <D:resourcetype/>
    <D:displayname/>
    <C:supported-calendar-component-set/>
  </D:prop>
</D:propfind>"#;
    let list_xml = propfind(client, &home_url, "1", list_propfind, user, pass).await?;
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    for resp in extract_xml_elements(&list_xml, "response") {
        if !has_calendar_resourcetype(&resp) || !supports_vevent(&resp) {
            continue;
        }
        let Some(href) = extract_direct_href(&resp, &home_url) else {
            continue;
        };
        let normalized = ensure_trailing_slash(&href);
        let lower = normalized.to_ascii_lowercase();
        if lower.contains("contact_birthdays")
            || lower.contains("inbox")
            || lower.contains("outbox")
        {
            secondary.push(normalized);
        } else if !primary.contains(&normalized) {
            primary.push(normalized);
        }
    }
    for s in secondary {
        if !primary.contains(&s) {
            primary.push(s);
        }
    }
    anyhow::ensure!(!primary.is_empty(), "No CalDAV calendar collections found");
    Ok(primary)
}

fn ensure_trailing_slash(url: &str) -> String {
    if url.ends_with('/') {
        url.to_string()
    } else {
        format!("{url}/")
    }
}

async fn resolve_writable_collection(
    client: &reqwest::Client,
    cal: &CalendarConfig,
    password: &str,
) -> Result<String> {
    let raw = cal.url.trim();
    if raw.is_empty() {
        return Err(NotConfigured.into());
    }
    anyhow::ensure!(
        !is_direct_ics_url(raw),
        "Cannot write to a read-only .ics feed URL"
    );
    let cols = discover_calendars(client, raw, &cal.username, password).await?;
    cols.into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No writable CalDAV calendar collection found"))
}

async fn fetch_caldav_report(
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

async fn find_event_href_by_uid(
    client: &reqwest::Client,
    collection_url: &str,
    uid: &str,
    user: &str,
    pass: &str,
) -> Result<Option<String>> {
    let report_body = format!(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<C:calendar-query xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:prop><D:getetag/></D:prop>
  <C:filter>
    <C:comp-filter name="VCALENDAR">
      <C:comp-filter name="VEVENT">
        <C:prop-filter name="UID">
          <C:text-match collation="i;octet">{}</C:text-match>
        </C:prop-filter>
      </C:comp-filter>
    </C:comp-filter>
  </C:filter>
</C:calendar-query>"#,
        escape_xml(uid)
    );
    let method = reqwest::Method::from_bytes(b"REPORT")?;
    let resp = apply_auth(
        client
            .request(method, collection_url)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(report_body),
        user,
        pass,
    )
    .send()
    .await?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let xml = resp.text().await?;
    for elem in extract_xml_elements(&xml, "response") {
        if let Some(href) = extract_direct_href(&elem, collection_url) {
            return Ok(Some(href));
        }
    }
    Ok(None)
}

fn sanitize_uid(uid: &str) -> Result<String> {
    let clean = uid.trim().trim_end_matches(".ics");
    anyhow::ensure!(!clean.is_empty(), "Event UID cannot be empty");
    anyhow::ensure!(
        !clean.contains('/') && !clean.contains('\\') && !clean.contains(".."),
        "Invalid event UID '{clean}'"
    );
    Ok(clean.to_string())
}

pub async fn create_event(
    config: &Config,
    title: &str,
    start_iso: &str,
    end_iso: Option<&str>,
    location: &str,
    description: &str,
) -> Result<String> {
    let cal: CalendarConfig = config.section("calendar");
    let password = config.secret("CALENDAR_PASSWORD").unwrap_or_default();
    let client = build_client()?;
    let collection = resolve_writable_collection(&client, &cal, &password).await?;

    let seq = UID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let uid = format!("homepot-{}-{seq}@dexa.local", Utc::now().timestamp_millis());
    let ics = format_vevent_ics(&uid, title, start_iso, end_iso, location, description)?;
    let event_url = format!("{collection}{uid}.ics");

    let resp = apply_auth(
        client
            .put(&event_url)
            .header("Content-Type", "text/calendar; charset=utf-8")
            .header("If-None-Match", "*")
            .body(ics),
        &cal.username,
        &password,
    )
    .send()
    .await
    .context("CalDAV PUT create event")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        anyhow::bail!("CalDAV create failed ({status}): {body}");
    }
    Ok(uid)
}

pub async fn update_event(
    config: &Config,
    uid: &str,
    title: Option<&str>,
    start_iso: Option<&str>,
    end_iso: Option<&str>,
    location: Option<&str>,
    description: Option<&str>,
) -> Result<String> {
    let clean_uid = sanitize_uid(uid)?;
    let cal: CalendarConfig = config.section("calendar");
    let password = config.secret("CALENDAR_PASSWORD").unwrap_or_default();
    let client = build_client()?;
    let collection = resolve_writable_collection(&client, &cal, &password).await?;

    let default_url = format!("{collection}{clean_uid}.ics");
    let get_resp = apply_auth(client.get(&default_url), &cal.username, &password)
        .send()
        .await?;
    let (target_url, existing) = if get_resp.status().is_success() {
        let body = get_resp.text().await.unwrap_or_default();
        (default_url, parse_ics(&body).into_iter().next())
    } else if let Some(alt_url) =
        find_event_href_by_uid(&client, &collection, &clean_uid, &cal.username, &password).await?
    {
        let r2 = apply_auth(client.get(&alt_url), &cal.username, &password)
            .send()
            .await?;
        let ev = if r2.status().is_success() {
            parse_ics(&r2.text().await.unwrap_or_default())
                .into_iter()
                .next()
        } else {
            None
        };
        (alt_url, ev)
    } else {
        (default_url, None)
    };

    let merged_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|e| e.summary.clone()))
        .ok_or_else(|| anyhow::anyhow!("title is required when event cannot be fetched first"))?;

    let merged_start = start_iso
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            existing.as_ref().map(|e| {
                if e.all_day {
                    e.start.format("%Y-%m-%d").to_string()
                } else {
                    e.start.to_rfc3339()
                }
            })
        })
        .ok_or_else(|| {
            anyhow::anyhow!("start_iso is required when event cannot be fetched first")
        })?;

    let merged_end = end_iso
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            existing.as_ref().and_then(|e| {
                e.end.map(|dt| {
                    if e.all_day {
                        dt.format("%Y-%m-%d").to_string()
                    } else {
                        dt.to_rfc3339()
                    }
                })
            })
        });

    let merged_location = location
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|e| e.location.clone()))
        .unwrap_or_default();

    let merged_description = description
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|e| e.description.clone()))
        .unwrap_or_default();

    let ics = format_vevent_ics(
        &clean_uid,
        &merged_title,
        &merged_start,
        merged_end.as_deref(),
        &merged_location,
        &merged_description,
    )?;

    let resp = apply_auth(
        client
            .put(&target_url)
            .header("Content-Type", "text/calendar; charset=utf-8")
            .body(ics),
        &cal.username,
        &password,
    )
    .send()
    .await
    .context("CalDAV PUT update event")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        anyhow::bail!("CalDAV update failed ({status}): {body}");
    }
    Ok(clean_uid)
}

pub async fn delete_event(config: &Config, uid: &str) -> Result<String> {
    let clean_uid = sanitize_uid(uid)?;
    let cal: CalendarConfig = config.section("calendar");
    let password = config.secret("CALENDAR_PASSWORD").unwrap_or_default();
    let client = build_client()?;
    let collection = resolve_writable_collection(&client, &cal, &password).await?;

    let direct_url = format!("{collection}{clean_uid}.ics");
    let resp = apply_auth(client.delete(&direct_url), &cal.username, &password)
        .send()
        .await
        .context("CalDAV DELETE event")?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        if let Some(alt_url) =
            find_event_href_by_uid(&client, &collection, &clean_uid, &cal.username, &password)
                .await?
        {
            let r2 = apply_auth(client.delete(&alt_url), &cal.username, &password)
                .send()
                .await
                .context("CalDAV DELETE event by href")?;
            if !r2.status().is_success() {
                anyhow::bail!("CalDAV delete failed (HTTP {})", r2.status());
            }
            return Ok(clean_uid);
        }
    }

    if !resp.status().is_success() {
        anyhow::bail!("CalDAV delete failed (HTTP {})", resp.status());
    }
    Ok(clean_uid)
}

/// Serialize a valid RFC 5545 VCALENDAR / VEVENT string.
pub fn format_vevent_ics(
    uid: &str,
    summary: &str,
    start_iso: &str,
    end_iso: Option<&str>,
    location: &str,
    description: &str,
) -> Result<String> {
    let clean_summary = summary.trim();
    anyhow::ensure!(!clean_summary.is_empty(), "Event title cannot be empty");
    let clean_uid = uid.trim();
    anyhow::ensure!(!clean_uid.is_empty(), "Event UID cannot be empty");

    let (dtstart_line, dtend_line) = format_start_end_lines(start_iso, end_iso)?;
    let dtstamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();

    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//Dexa//Homepot//EN".to_string(),
        "BEGIN:VEVENT".to_string(),
        fold_ics_line(&format!("UID:{}", escape_ics_text(clean_uid))),
        format!("DTSTAMP:{dtstamp}"),
        dtstart_line,
        dtend_line,
        fold_ics_line(&format!("SUMMARY:{}", escape_ics_text(clean_summary))),
    ];

    if !location.trim().is_empty() {
        lines.push(fold_ics_line(&format!(
            "LOCATION:{}",
            escape_ics_text(location.trim())
        )));
    }
    if !description.trim().is_empty() {
        lines.push(fold_ics_line(&format!(
            "DESCRIPTION:{}",
            escape_ics_text(description.trim())
        )));
    }
    lines.push("END:VEVENT".to_string());
    lines.push("END:VCALENDAR".to_string());

    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    Ok(out)
}

fn format_start_end_lines(start_iso: &str, end_iso: Option<&str>) -> Result<(String, String)> {
    let s = start_iso.trim();
    if let Ok(start_d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let parsed_end = end_iso
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .and_then(|e| {
                NaiveDate::parse_from_str(e, "%Y-%m-%d")
                    .ok()
                    .or_else(|| parse_datetime_utc(e).ok().map(|dt| dt.date_naive()))
            });
        let end_d = match parsed_end {
            Some(d) if d > start_d => d,
            _ => start_d + Duration::days(1),
        };
        return Ok((
            format!("DTSTART;VALUE=DATE:{}", start_d.format("%Y%m%d")),
            format!("DTEND;VALUE=DATE:{}", end_d.format("%Y%m%d")),
        ));
    }

    let start_utc = parse_datetime_utc(s).with_context(|| {
        format!("Invalid start_iso '{s}' (expected RFC3339, YYYY-MM-DDTHH:MM, or YYYY-MM-DD)")
    })?;
    let end_utc = match end_iso.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => parse_datetime_utc(e).with_context(|| format!("Invalid end_iso '{e}'"))?,
        None => start_utc + Duration::hours(1),
    };
    let end_utc = if end_utc <= start_utc {
        start_utc + Duration::hours(1)
    } else {
        end_utc
    };
    Ok((
        format!("DTSTART:{}", start_utc.format("%Y%m%dT%H%M%SZ")),
        format!("DTEND:{}", end_utc.format("%Y%m%dT%H%M%SZ")),
    ))
}

fn parse_datetime_utc(s: &str) -> Result<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(ldt) = Local.from_local_datetime(&ndt).earliest() {
                return Ok(ldt.with_timezone(&Utc));
            }
        }
    }
    anyhow::bail!("Cannot parse datetime '{s}'")
}

fn escape_ics_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

fn fold_ics_line(line: &str) -> String {
    if line.len() <= 75 {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut rest = line;
    let mut first = true;
    while !rest.is_empty() {
        let limit = if first { 75 } else { 74 };
        let mut split = rest.len().min(limit);
        while split > 0 && !rest.is_char_boundary(split) {
            split -= 1;
        }
        if split == 0 {
            split = rest
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(rest.len());
        }
        if !first {
            out.push_str("\r\n ");
        }
        out.push_str(&rest[..split]);
        rest = &rest[split..];
        first = false;
    }
    out
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#13;", "\r")
}

/// Extract inner XML of all elements whose local tag name matches `local_name` (namespace-agnostic).
fn extract_xml_elements(xml: &str, local_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let target = local_name.to_ascii_lowercase();
    let mut pos = 0usize;

    while pos < lower.len() {
        let Some(lt_rel) = lower[pos..].find('<') else {
            break;
        };
        let start = pos + lt_rel;
        if lower[start..].starts_with("</") || lower[start..].starts_with("<?") {
            pos = start + 2;
            continue;
        }
        let Some(gt_rel) = lower[start..].find('>') else {
            break;
        };
        let tag_header = &lower[start + 1..start + gt_rel];
        let tag_token = tag_header.split_whitespace().next().unwrap_or("");
        let tag_local = tag_token
            .rsplit(':')
            .next()
            .unwrap_or(tag_token)
            .trim_end_matches('/');

        if tag_local == target {
            if tag_header.trim_end().ends_with('/') {
                out.push(String::new());
                pos = start + gt_rel + 1;
                continue;
            }
            let content_start = start + gt_rel + 1;
            // Find matching closing tag </...local_name>
            let mut search = content_start;
            let mut end_idx = None;
            while search < lower.len() {
                let Some(close_rel) = lower[search..].find("</") else {
                    break;
                };
                let cstart = search + close_rel;
                let Some(cgt_rel) = lower[cstart..].find('>') else {
                    break;
                };
                let ctag = lower[cstart + 2..cstart + cgt_rel].trim();
                let clocal = ctag.rsplit(':').next().unwrap_or(ctag);
                if clocal == target {
                    end_idx = Some((cstart, cstart + cgt_rel + 1));
                    break;
                }
                search = cstart + 2;
            }
            if let Some((inner_end, next_pos)) = end_idx {
                out.push(xml[content_start..inner_end].to_string());
                pos = next_pos;
                continue;
            }
        }
        pos = start + gt_rel + 1;
    }
    out
}

fn resolve_href(base_url: &str, raw_href: &str) -> Option<String> {
    let clean = unescape_xml(raw_href.trim());
    if clean.is_empty() {
        return None;
    }
    if let Ok(base) = Url::parse(base_url) {
        if let Ok(joined) = base.join(&clean) {
            return Some(joined.to_string());
        }
    }
    if clean.starts_with("http://") || clean.starts_with("https://") {
        Some(clean)
    } else {
        None
    }
}

fn extract_nested_href(xml: &str, wrapper_tag: &str, base_url: &str) -> Option<String> {
    for inner in extract_xml_elements(xml, wrapper_tag) {
        if let Some(href) = extract_direct_href(&inner, base_url) {
            return Some(href);
        }
    }
    None
}

fn extract_direct_href(xml: &str, base_url: &str) -> Option<String> {
    for h in extract_xml_elements(xml, "href") {
        if let Some(resolved) = resolve_href(base_url, &h) {
            return Some(resolved);
        }
    }
    None
}

fn has_calendar_resourcetype(response_xml: &str) -> bool {
    for rt in extract_xml_elements(response_xml, "resourcetype") {
        let lower = rt.to_ascii_lowercase();
        let is_cal = lower.contains(":calendar") || lower.contains("<calendar");
        let is_sched = lower.contains("schedule-inbox") || lower.contains("schedule-outbox");
        if is_cal && !is_sched {
            return true;
        }
    }
    false
}

fn supports_vevent(response_xml: &str) -> bool {
    let sets = extract_xml_elements(response_xml, "supported-calendar-component-set");
    if sets.is_empty() {
        return true;
    }
    sets.iter()
        .any(|s| s.to_ascii_uppercase().contains("VEVENT"))
}

/// Unfold RFC 5545 continuation lines (CRLF or LF followed by space/tab).
pub fn unfold_ics(raw: &str) -> Vec<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for line in normalized.split('\n') {
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(prev) = lines.last_mut() {
                prev.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines
}

fn unescape_ics_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse an ICS date/datetime value into `(DateTime<Local>, all_day)`.
fn parse_ics_dt(val: &str) -> Option<(DateTime<Local>, bool)> {
    let v = val.trim();
    if v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()) {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        let ndt = d.and_hms_opt(0, 0, 0)?;
        let dt = Local.from_local_datetime(&ndt).earliest()?;
        return Some((dt, true));
    }
    if let Some(utc_str) = v.strip_suffix('Z') {
        let ndt = NaiveDateTime::parse_from_str(utc_str, "%Y%m%dT%H%M%S").ok()?;
        let utc_dt = DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc);
        return Some((utc_dt.with_timezone(&Local), false));
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S") {
        let dt = Local.from_local_datetime(&ndt).earliest()?;
        return Some((dt, false));
    }
    None
}

pub fn parse_ics(raw: &str) -> Vec<CalendarEvent> {
    let mut events = Vec::new();
    let mut in_event = false;
    let mut uid = String::new();
    let mut summary = String::new();
    let mut location = String::new();
    let mut description = String::new();
    let mut start: Option<(DateTime<Local>, bool)> = None;
    let mut end: Option<DateTime<Local>> = None;

    for line in unfold_ics(raw) {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            uid.clear();
            summary.clear();
            location.clear();
            description.clear();
            start = None;
            end = None;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event {
                if let Some((st, all_day)) = start.take() {
                    events.push(CalendarEvent {
                        uid: uid.clone(),
                        summary: if summary.is_empty() {
                            "(Untitled)".into()
                        } else {
                            summary.clone()
                        },
                        start: st,
                        end: end.take(),
                        all_day,
                        location: location.clone(),
                        description: description.clone(),
                    });
                }
            }
            in_event = false;
            continue;
        }
        if !in_event {
            continue;
        }
        let Some((key_part, val)) = trimmed.split_once(':') else {
            continue;
        };
        let prop = key_part
            .split(';')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        match prop.as_str() {
            "UID" => uid = unescape_ics_text(val),
            "SUMMARY" => summary = unescape_ics_text(val),
            "LOCATION" => location = unescape_ics_text(val),
            "DESCRIPTION" => description = unescape_ics_text(val),
            "DTSTART" => start = parse_ics_dt(val),
            "DTEND" => end = parse_ics_dt(val).map(|(dt, _)| dt),
            _ => {}
        }
    }
    events.sort_by_key(|e| e.start);
    events
}

pub fn filter_events(
    events: Vec<CalendarEvent>,
    range: CalendarRange,
    today: NaiveDate,
) -> Vec<CalendarEvent> {
    let (start_date, end_date) = match range {
        CalendarRange::Today => (today, today),
        CalendarRange::Tomorrow => {
            let t = today + Duration::days(1);
            (t, t)
        }
        CalendarRange::Week => (today, today + Duration::days(6)),
        CalendarRange::Days(n) => (today, today + Duration::days(n as i64)),
    };
    events
        .into_iter()
        .filter(|e| {
            let s = e.start.date_naive();
            let end_d = match e.end {
                Some(end_dt) if e.all_day => {
                    // RFC 5545 all-day DTEND is exclusive.
                    let d = end_dt.date_naive();
                    if d > s {
                        d - Duration::days(1)
                    } else {
                        d
                    }
                }
                Some(end_dt) => end_dt.date_naive(),
                None => s,
            };
            s <= end_date && end_d >= start_date
        })
        .collect()
}

pub fn format_events(events: &[CalendarEvent], use_24h: bool) -> String {
    if events.is_empty() {
        return "No events scheduled.".into();
    }
    let fmt = if use_24h { "%H:%M" } else { "%I:%M %p" };
    events
        .iter()
        .map(|e| {
            let time_str = if e.all_day {
                format!("{} (all day)", e.start.format("%a %b %-d"))
            } else {
                format!("{} {}", e.start.format("%a %b %-d"), e.start.format(fmt))
            };
            let loc = if e.location.is_empty() {
                String::new()
            } else {
                format!(" ({})", e.location)
            };
            let uid_part = if e.uid.is_empty() {
                String::new()
            } else {
                format!(" [uid: {}]", e.uid)
            };
            format!("- {time_str}: {}{loc}{uid_part}", e.summary)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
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
            "homepot-test-1@dexa.local",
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
        assert_eq!(ev.uid, "homepot-test-1@dexa.local");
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
            "homepot-allday@dexa.local",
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
        let set = Config::from_toml_str(
            "[calendar]\nurl = \"https://cloud.example.com/remote.php/dav\"\n",
        )
        .unwrap();
        assert!(is_configured(&set));
    }
}
