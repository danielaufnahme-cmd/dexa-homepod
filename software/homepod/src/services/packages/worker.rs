//! Background work: the email scan, carrier polling and the task that runs both.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use super::shipping_email::{looks_like_shipping, parse_shipping_email};
use super::status::status_from_tracking_json;
use super::tracking::{all_alnum, carrier_of_number};
use serde_json::Value;

use crate::bus::{Event, PackageItem, PackageStatus};
use crate::services::{email, ServiceState};

const EMAIL_SCAN_EVERY: Duration = Duration::from_secs(10 * 60);
const POLL_EVERY: Duration = Duration::from_secs(30 * 60);

/// JSON tracking address we can ask without a browser. None = this carrier cannot be polled.
fn poll_endpoint(item: &PackageItem, dhl_key: bool) -> Option<String> {
    let t = &item.tracking;
    if !all_alnum(t) {
        return None;
    }
    let by_number = carrier_of_number(t).filter(|c| !c.is_empty());
    match by_number.unwrap_or(item.carrier.as_str()) {
        "AliExpress" => Some(format!("https://global.cainiao.com/global/detail.json?mailNos={t}&lang=en-US")),
        "GLS" => Some(format!("https://gls-group.com/app/service/open/rest/EU/en/rstt001?match={t}")),
        "Correos" => Some(format!("https://api1.correos.es/digital-services/searchengines/api/v1/?text={t}&language=EN&searchType=envio")),
        "DHL" if dhl_key => Some(format!("https://api-eu.dhl.com/track/shipments?trackingNumber={t}")),
        _ => None,
    }
}

/// Look at new emails for shipping notices. Without an email account this quietly does nothing.
pub async fn scan_email(st: &ServiceState) -> Result<usize> {
    let recent = email::list_recent(&st.config, 20).await?;
    let uids: Vec<u64> = recent.iter().map(|m| m.uid).collect();
    let unseen = st.packages.unseen(&uids);
    let mut found = 0;
    for mail in recent.iter().filter(|m| unseen.contains(&m.uid)) {
        if looks_like_shipping(&mail.from, &mail.subject) {
            let msg = email::read_message(&st.config, mail.uid).await?;
            if let Some(x) = parse_shipping_email(&mail.from, &mail.subject, &msg.body) {
                st.packages
                    .upsert(&x.carrier, &x.tracking, &x.label, Some(x.status), "email")?;
                found += 1;
            }
        }
        st.packages.mark_seen(mail.uid);
    }
    Ok(found)
}

/// Ask the carriers that answer in JSON. Offline or blocked: the parcel keeps its status.
pub async fn poll_carriers(st: &ServiceState, http: &reqwest::Client) {
    let dhl_key = st.config.secret("DHL_API_KEY").filter(|k| !k.is_empty());
    for item in st
        .packages
        .list()
        .into_iter()
        .filter(|i| i.status != PackageStatus::Delivered)
    {
        let Some(url) = poll_endpoint(&item, dhl_key.is_some()) else {
            continue;
        };
        let mut req = http.get(&url).header("Accept", "application/json");
        if let (true, Some(key)) = (url.contains("dhl.com"), &dhl_key) {
            req = req.header("DHL-API-Key", key);
        }
        let answer = match req.send().await {
            Ok(resp) if resp.status().is_success() => resp.json::<Value>().await.ok(),
            Ok(_) => None,
            // Offline: say nothing and try again next time.
            Err(_) => return,
        };
        match answer {
            Some(v) => st
                .packages
                .set_polled(item.id, status_from_tracking_json(&v), ""),
            None => st
                .packages
                .set_polled(item.id, None, "Live tracking unavailable"),
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // The list on the screen follows the lock: hidden when it closes, back when it opens.
    let mut ev = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::LockState { .. }) => st_ev.packages.emit(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    rt.spawn(async move {
        let http = match reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("homepod")
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("packages: no http client: {e}");
                return;
            }
        };
        tokio::time::sleep(Duration::from_secs(20)).await;
        let mut last_poll: Option<std::time::Instant> = None;
        loop {
            st.packages.set_quiet(st.settings.snapshot().night_mode);
            st.packages.prune();
            if let Err(e) = scan_email(&st).await {
                tracing::debug!("packages: email scan skipped: {e:#}");
            }
            if last_poll.is_none_or(|t| t.elapsed() >= POLL_EVERY) {
                last_poll = Some(std::time::Instant::now());
                poll_carriers(&st, &http).await;
            }
            // Mail is read every 10 minutes at the desk, slower on battery, not at all in School Carry Mode.
            crate::services::power_save::poll_sleep(EMAIL_SCAN_EVERY).await;
        }
    });
}
