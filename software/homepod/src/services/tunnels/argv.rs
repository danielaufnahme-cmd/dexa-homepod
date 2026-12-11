//! Building the exact `ssh` argument lists (terminal session and background forwards); key-only, host after `--`.

use std::path::PathBuf;

use anyhow::{bail, Result};

use crate::services::tooltypes::TunnelSpec;

use super::*;

pub(super) fn login_args(spec: &TunnelSpec) -> Vec<String> {
    let mut a = vec![
        "-p".into(),
        if spec.port == 0 { 22 } else { spec.port }.to_string(),
    ];
    if !spec.key_path.is_empty() {
        a.extend([
            "-i".into(),
            spec.key_path.clone(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
        ]);
    }
    a
}

pub(super) fn destination(spec: &TunnelSpec) -> String {
    if spec.user.is_empty() {
        spec.host.clone()
    } else {
        format!("{}@{}", spec.user, spec.host)
    }
}

/// The `ssh` argument list for an interactive session in the terminal (never run through a shell). Key-based login
/// only: no password or keyboard-interactive prompt can appear.
pub fn session_argv(
    spec: &TunnelSpec,
    cfg: &TunnelConfig,
    roots: &[PathBuf],
) -> Result<Vec<String>> {
    validate(spec, roots)?;
    let mut a: Vec<String> = [
        "-t",
        "-o",
        "BatchMode=yes",
        "-o",
        "PreferredAuthentications=publickey",
        "-o",
        "PasswordAuthentication=no",
        "-o",
        "KbdInteractiveAuthentication=no",
        "-o",
        "ServerAliveInterval=30",
    ]
    .map(String::from)
    .to_vec();
    if cfg.accept_new_host_keys {
        a.extend(["-o".into(), "StrictHostKeyChecking=accept-new".into()]);
    }
    a.extend(login_args(spec));
    a.push("--".into());
    a.push(destination(spec));
    Ok(a)
}

/// The exact `ssh -N` argument list of the port forwards (never run through a shell).
pub fn build_argv(spec: &TunnelSpec, cfg: &TunnelConfig, roots: &[PathBuf]) -> Result<Vec<String>> {
    validate(spec, roots)?;
    if spec.forwards.is_empty() {
        bail!("this server has no port forwards");
    }
    let mut a: Vec<String> = [
        "-N",
        "-T",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "BatchMode=yes",
        "-o",
        "ServerAliveInterval=30",
        "-o",
        "ServerAliveCountMax=3",
    ]
    .map(String::from)
    .to_vec();
    if cfg.accept_new_host_keys {
        a.extend(["-o".into(), "StrictHostKeyChecking=accept-new".into()]);
    }
    a.extend(login_args(spec));
    for f in &spec.forwards {
        a.extend(forward_args(f, spec.expose)?);
    }
    a.push("--".into());
    a.push(destination(spec));
    Ok(a)
}

/// Last useful line of ssh's stderr, safe to show.
pub fn clean_error(text: &str) -> String {
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    line.chars().filter(|c| !c.is_control()).take(160).collect()
}
