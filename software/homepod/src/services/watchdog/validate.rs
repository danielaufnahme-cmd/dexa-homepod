//! Checking that a watchdog server entry is well formed (kind, host, port) before it is saved.

use anyhow::Result;

use super::*;

pub(super) fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && !h.starts_with('-')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

pub(super) fn split_host_port(target: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    let t = target.trim();
    if let Some(rest) = t.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => default_port?,
            None => return None,
        };
        return Some((host.to_owned(), port));
    }
    match t.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_owned(), p.parse().ok()?)),
        Some(_) => None,
        None => Some((t.to_owned(), default_port?)),
    }
}

/// Is this entry something the watchdog may run?
pub fn validate_server(s: &ServerCfg) -> Result<(), String> {
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("Give every server a name of up to 40 characters".into());
    }
    let ok = match s.kind.as_str() {
        "http" => url::Url::parse(s.target.trim())
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some()),
        "tcp" => split_host_port(&s.target, None).is_some_and(|(h, p)| valid_host(&h) && p > 0),
        "tls" => {
            split_host_port(&s.target, Some(443)).is_some_and(|(h, p)| valid_host(&h) && p > 0)
        }
        "ping" => s.target.trim() == "gateway" || valid_host(s.target.trim()),
        _ => return Err("kind must be http, tcp, tls or ping".into()),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "'{}' is not a valid {} target",
            s.target.trim(),
            s.kind
        ))
    }
}
