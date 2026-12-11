//! CalDAV discovery: PROPFIND walk from the server root to the calendar collections.

use super::fetch::{apply_auth, is_direct_ics_url};
use super::xml::{
    extract_direct_href, extract_nested_href, extract_xml_elements, has_calendar_resourcetype,
    supports_vevent,
};
use super::{CalendarConfig, NotConfigured};
use anyhow::{Context, Result};

pub(super) async fn propfind(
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

pub(super) fn ensure_trailing_slash(url: &str) -> String {
    if url.ends_with('/') {
        url.to_string()
    } else {
        format!("{url}/")
    }
}

pub(super) async fn resolve_writable_collection(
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
