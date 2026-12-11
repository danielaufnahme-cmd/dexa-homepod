//! The four kinds of server check (http, tcp, tls, ping), each returning a `CheckResult`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use serde::Serialize;
use tokio::net::TcpStream;

use super::validate::{split_host_port, valid_host};
use super::*;

/// Outcome of one check: up or down, the detail and how long it took.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CheckResult {
    pub ok: bool,
    pub detail: String,
    pub ms: u64,
    pub cert_days: Option<i64>,
}

fn fail(detail: impl Into<String>, started: Instant) -> CheckResult {
    CheckResult {
        ok: false,
        detail: detail.into(),
        ms: started.elapsed().as_millis() as u64,
        cert_days: None,
    }
}

/// GET `url`; up when the status is below 500.
pub async fn check_http(url: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let client = match reqwest::Client::builder()
        .timeout(timeout)
        .user_agent("dexa-homepod-watchdog")
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail(e.to_string(), t0),
    };
    match client.get(url).send().await {
        Ok(r) => {
            let code = r.status().as_u16();
            CheckResult {
                ok: code < 500,
                detail: format!("HTTP {code}"),
                ms: t0.elapsed().as_millis() as u64,
                cert_days: None,
            }
        }
        Err(e) if e.is_timeout() => fail("timed out", t0),
        Err(e) if e.is_connect() => fail("connection failed", t0),
        Err(_) => fail("request failed", t0),
    }
}

/// Connect to `host:port`.
pub async fn check_tcp(target: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let Some((host, port)) = split_host_port(target, None) else {
        return fail("bad target", t0);
    };
    match tokio::time::timeout(timeout, TcpStream::connect((host.as_str(), port))).await {
        Ok(Ok(_)) => CheckResult {
            ok: true,
            detail: "connected".into(),
            ms: t0.elapsed().as_millis() as u64,
            cert_days: None,
        },
        Ok(Err(_)) => fail("connection refused or unreachable", t0),
        Err(_) => fail("timed out", t0),
    }
}

/// TLS handshake, plus the days left on the certificate.
pub async fn check_tls(target: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let Some((host, port)) = split_host_port(target, Some(443)) else {
        return fail("bad target", t0);
    };
    let run = async {
        let cfg = crate::services::email::tls_client_config();
        let name = rustls_pki_types::ServerName::try_from(host.clone())
            .map_err(|_| anyhow::anyhow!("bad host name"))?;
        let tcp = TcpStream::connect((host.as_str(), port))
            .await
            .context("connect")?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(cfg))
            .connect(name, tcp)
            .await
            .context("TLS handshake")?;
        let cert = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|c| c.first())
            .context("no certificate")?;
        let not_after = cert_not_after(cert.as_ref()).context("unreadable certificate")?;
        Ok::<i64, anyhow::Error>(days_until(not_after, chrono::Utc::now().timestamp()))
    };
    match tokio::time::timeout(timeout, run).await {
        Ok(Ok(days)) => CheckResult {
            ok: days >= 0,
            detail: format!("certificate valid for {days} more days"),
            ms: t0.elapsed().as_millis() as u64,
            cert_days: Some(days),
        },
        Ok(Err(e)) => fail(format!("{e:#}"), t0),
        Err(_) => fail("timed out", t0),
    }
}

/// One ICMP echo through the `ping` binary.
pub async fn check_ping(target: &str, timeout: Duration) -> CheckResult {
    let t0 = Instant::now();
    let host = if target == "gateway" {
        match crate::services::netsetup::default_gateway().await {
            Some(g) => g,
            None => return fail("no default gateway", t0),
        }
    } else {
        target.to_owned()
    };
    if !valid_host(&host) {
        return fail("bad target", t0);
    }
    let secs = timeout.as_secs().clamp(1, 30).to_string();
    let run = tokio::process::Command::new("ping")
        .args(["-c", "1", "-W", &secs, "--", &host])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match tokio::time::timeout(timeout + Duration::from_secs(2), run).await {
        Ok(Ok(s)) if s.success() => CheckResult {
            ok: true,
            detail: format!("reply from {host}"),
            ms: t0.elapsed().as_millis() as u64,
            cert_days: None,
        },
        Ok(Ok(_)) => fail(format!("no reply from {host}"), t0),
        Ok(Err(_)) => fail("ping is not available on this machine", t0),
        Err(_) => fail("timed out", t0),
    }
}

/// Run the check that matches the server's `kind`.
pub async fn run_check(s: &ServerCfg, timeout: Duration) -> CheckResult {
    match s.kind.as_str() {
        "http" => check_http(s.target.trim(), timeout).await,
        "tcp" => check_tcp(&s.target, timeout).await,
        "tls" => check_tls(&s.target, timeout).await,
        "ping" => check_ping(s.target.trim(), timeout).await,
        _ => fail("unknown kind", Instant::now()),
    }
}
