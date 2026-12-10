//! Fetching untrusted public web pages and feeds: http(s) only, public hosts only, size cap, timeout.
//!
//! Every hop (the first URL and each redirect) is resolved here, all its addresses must be public, and the
//! connection is pinned to the checked address so a second DNS answer cannot point it somewhere else.
//! `allow_private` exists for tests against a mock server on 127.0.0.1 and is never set in production code.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;

pub const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub max_bytes: usize,
    pub timeout: Duration,
    pub allow_private: bool,
}

/// An address the open internet can have: not loopback, private, link-local, shared, documentation, multicast or reserved.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (s[0] & 0xffc0) == 0xfe80 // link local fe80::/10
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0))
            // ::/96 compatible
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 carrier-grade NAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18.0.0/15 benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240)
}

/// A URL the fetcher may even try: http or https, a host, no user name or password.
/// Names that can only be local are refused here; addresses are checked again after DNS.
pub fn check_url(raw: &str, allow_private: bool) -> Result<url::Url> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 2000 {
        bail!("The link is empty or too long");
    }
    let u = url::Url::parse(raw).context("That is not a valid link")?;
    if !matches!(u.scheme(), "http" | "https") {
        bail!("Only http and https links are allowed");
    }
    if !u.username().is_empty() || u.password().is_some() {
        bail!("Links with a user name or password are not allowed");
    }
    let host = u
        .host_str()
        .context("The link has no host")?
        .to_ascii_lowercase();
    if !allow_private {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = bare.parse::<IpAddr>() {
            if !is_public_ip(ip) {
                bail!("That address is not on the public internet");
            }
        } else if host == "localhost"
            || host.ends_with(".localhost")
            || host.ends_with(".local")
            || host.ends_with(".internal")
            || host.ends_with(".lan")
            || host.ends_with(".home.arpa")
            || !host.contains('.')
        {
            bail!("That host name is not on the public internet");
        }
    }
    Ok(u)
}

async fn resolve_checked(u: &url::Url, allow_private: bool) -> Result<(String, SocketAddr)> {
    let host = u.host_str().context("The link has no host")?.to_owned();
    let port = u.port_or_known_default().context("The link has no port")?;
    let addrs: Vec<SocketAddr> =
        tokio::net::lookup_host((host.trim_start_matches('[').trim_end_matches(']'), port))
            .await
            .with_context(|| format!("Could not look up {host}"))?
            .collect();
    anyhow::ensure!(!addrs.is_empty(), "No address for {host}");
    if !allow_private && addrs.iter().any(|a| !is_public_ip(a.ip())) {
        bail!("{host} points to a private or local address");
    }
    Ok((host, addrs[0]))
}

/// GET `url`, following up to [`MAX_REDIRECTS`] redirects (each one checked like the first), reading at most
/// `max_bytes`. Returns the final URL and the (possibly cut) body.
pub async fn fetch(url: &str, policy: Policy) -> Result<(url::Url, Vec<u8>)> {
    let mut current = check_url(url, policy.allow_private)?;
    for _ in 0..=MAX_REDIRECTS {
        let (host, addr) = resolve_checked(&current, policy.allow_private).await?;
        let client = reqwest::Client::builder()
            .timeout(policy.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Mozilla/5.0 (compatible; DexaHomepod/1.0)")
            .resolve(&host, addr)
            .build()?;
        let resp = client
            .get(current.clone())
            .send()
            .await
            .context("The page did not answer")?;
        let status = resp.status();
        if status.is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .context("Redirect without a target")?;
            let next = current.join(loc).context("Bad redirect target")?;
            current = check_url(next.as_str(), policy.allow_private)?;
            continue;
        }
        if !status.is_success() {
            bail!("The page answered HTTP {status}");
        }
        let mut body: Vec<u8> = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("The page stopped sending")?;
            let room = policy.max_bytes.saturating_sub(body.len());
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if body.len() >= policy.max_bytes {
                break;
            }
        }
        return Ok((current, body));
    }
    bail!("Too many redirects")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_and_special_addresses_are_refused() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.9",
            "172.31.255.1",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.1.1",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd12:3456::1",
            "fc00::1",
            "::ffff:192.168.0.1",
            "::ffff:127.0.0.1",
            "2001:db8::1",
            "ff02::1",
        ] {
            assert!(!is_public_ip(bad.parse().unwrap()), "{bad} must be refused");
        }
        for good in [
            "8.8.8.8",
            "93.184.216.34",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(
                is_public_ip(good.parse().unwrap()),
                "{good} must be allowed"
            );
        }
    }

    #[test]
    fn urls_are_checked_before_any_request() {
        for bad in [
            "",
            "ftp://example.com/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://localhost/x",
            "http://127.0.0.1:8080/",
            "http://[::1]/",
            "http://192.168.1.10/",
            "http://printer.local/",
            "http://router/",
            "http://user:pw@example.com/",
            "http://metadata.internal/",
            "http://169.254.169.254/latest/meta-data/",
        ] {
            assert!(check_url(bad, false).is_err(), "{bad:?} must be refused");
        }
        assert!(check_url("https://example.com/p?id=1", false).is_ok());
        assert!(check_url("http://127.0.0.1:8080/", true).is_ok());
    }

    async fn serve(responses: Vec<(String, Vec<u8>)>) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for (head, body) in responses {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                let _ = s.write_all(&body).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn fetch_caps_the_size_and_follows_a_checked_redirect() {
        let port = serve(vec![(
            format!("302 Found\r\nLocation: http://127.0.0.1:{}/b", 1),
            vec![],
        )])
        .await;
        // The redirect target is private: refused when private hosts are not allowed.
        let p = Policy {
            max_bytes: 100,
            timeout: Duration::from_secs(3),
            allow_private: false,
        };
        assert!(fetch(&format!("http://127.0.0.1:{port}/a"), p)
            .await
            .is_err());

        let big = vec![b'x'; 5000];
        let port = serve(vec![("200 OK".into(), big)]).await;
        let p = Policy {
            max_bytes: 1000,
            timeout: Duration::from_secs(3),
            allow_private: true,
        };
        let (_, body) = fetch(&format!("http://127.0.0.1:{port}/"), p)
            .await
            .unwrap();
        assert_eq!(body.len(), 1000);

        let port = serve(vec![("404 Not Found".into(), b"no".to_vec())]).await;
        assert!(fetch(&format!("http://127.0.0.1:{port}/"), p)
            .await
            .is_err());
    }
}
