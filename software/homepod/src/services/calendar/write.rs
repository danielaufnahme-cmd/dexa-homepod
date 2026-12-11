//! Creating, updating and deleting events over CalDAV (PUT / DELETE).

use super::discovery::resolve_writable_collection;
use super::fetch::{apply_auth, build_client};
use super::ics_read::parse_ics;
use super::ics_write::format_vevent_ics;
use super::xml::{escape_xml, extract_direct_href, extract_xml_elements};
use super::{CalendarConfig, UID_COUNTER};
use crate::config::Config;
use anyhow::{Context, Result};
use chrono::Utc;
use std::sync::atomic::Ordering;

pub(super) async fn find_event_href_by_uid(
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

pub(super) fn sanitize_uid(uid: &str) -> Result<String> {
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
    let uid = format!("homepod-{}-{seq}@dexa.local", Utc::now().timestamp_millis());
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
