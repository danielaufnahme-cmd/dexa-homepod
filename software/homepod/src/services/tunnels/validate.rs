//! Validation of SSH server entries: host, user, ports, bind addresses and key paths. Nothing here reaches a shell.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::services::tooltypes::{ForwardSpec, TunnelSpec};

use super::*;

fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// A plain host name or address: letters, digits, `.`, `-`, `_`, no leading dot, at most 253 characters.
pub fn valid_host(h: &str) -> bool {
    plain(h)
        && h.len() <= 253
        && !h.starts_with('.')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
}

/// A plain user name (letters, digits, `.`, `-`, `_`, at most 32 characters); empty means the default user.
pub fn valid_user(u: &str) -> bool {
    u.is_empty()
        || (plain(u)
            && u.len() <= 32
            && u.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'))
}

fn valid_port(s: &str) -> Option<u16> {
    s.parse::<u16>().ok().filter(|p| *p != 0)
}

/// `port` or `address:port` (address: IPv4, `localhost` or `[::1]`-style). Returns `(address, port)`.
pub fn parse_bind(bind: &str) -> Result<(String, u16)> {
    if !plain(bind)
        && !bind
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '[')
    {
        bail!("bad listen address");
    }
    if bind.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("bad listen address");
    }
    let (addr, port) = match bind.rsplit_once(':') {
        Some((a, p)) => (a.to_owned(), p),
        None => ("127.0.0.1".to_owned(), bind),
    };
    let Some(port) = valid_port(port) else {
        bail!("bad listen port")
    };
    let ok = addr == "localhost"
        || addr == "*"
        || addr.parse::<std::net::Ipv4Addr>().is_ok()
        || (addr.starts_with('[')
            && addr.ends_with(']')
            && addr[1..addr.len() - 1]
                .parse::<std::net::Ipv6Addr>()
                .is_ok());
    if !ok {
        bail!("bad listen address");
    }
    Ok((addr, port))
}

/// Is `addr` `localhost`, `[::1]` or an IPv4 loopback address?
pub fn is_loopback_addr(addr: &str) -> bool {
    addr == "localhost"
        || addr == "[::1]"
        || addr
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|a| a.is_loopback())
}

fn parse_target(t: &str) -> Result<(String, u16)> {
    let Some((h, p)) = t.rsplit_once(':') else {
        bail!("target must be host:port")
    };
    let Some(p) = valid_port(p) else {
        bail!("bad target port")
    };
    if !valid_host(h) {
        bail!("bad target host");
    }
    Ok((h.to_owned(), p))
}

/// The `-L` / `-R` / `-D` argument pair for one forward.
pub fn forward_args(f: &ForwardSpec, expose: bool) -> Result<[String; 2]> {
    let (addr, port) = parse_bind(&f.bind)?;
    if !is_loopback_addr(&addr) && !expose {
        bail!("listening on {addr} needs 'expose' to be switched on for this entry");
    }
    match f.kind.as_str() {
        "dynamic" => {
            if !f.target.is_empty() {
                bail!("a dynamic (SOCKS) forward has no target");
            }
            Ok(["-D".into(), format!("{addr}:{port}")])
        }
        kind @ ("local" | "remote") => {
            let (th, tp) = parse_target(&f.target)?;
            Ok([
                if kind == "local" { "-L" } else { "-R" }.into(),
                format!("{addr}:{port}:{th}:{tp}"),
            ])
        }
        _ => bail!("forward kind must be local, remote or dynamic"),
    }
}

/// Key files may only live in `~/.ssh` or `<data_dir>/ssh`.
pub fn valid_key_path(path: &str, roots: &[PathBuf]) -> bool {
    if path.is_empty() {
        return true;
    }
    if !plain(path)
        || path.len() > 300
        || !path.starts_with('/')
        || path.split('/').any(|s| s == "..")
    {
        return false;
    }
    roots.iter().any(|r| Path::new(path).starts_with(r))
}

/// Check every field of a server entry; the error says which one is wrong.
pub fn validate(spec: &TunnelSpec, roots: &[PathBuf]) -> Result<()> {
    let name = spec.name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
        bail!("name must be 1 to 40 characters");
    }
    if !valid_host(&spec.host) {
        bail!("bad host");
    }
    if !valid_user(&spec.user) {
        bail!("bad user");
    }
    if spec.forwards.len() > MAX_FORWARDS {
        bail!("an entry has at most {MAX_FORWARDS} forwards");
    }
    if !valid_key_path(&spec.key_path, roots) {
        bail!("key file must be a plain absolute path inside ~/.ssh or the data folder's ssh/ directory");
    }
    for f in &spec.forwards {
        forward_args(f, spec.expose)?;
    }
    Ok(())
}
