//! SSH quick commands: one tap runs one command on a saved server and shows its output.
//!
//! The argument list follows the same rules as the terminal session ([`super::session_argv`]): key-only login
//! (`BatchMode`, public key only), host and user validated, the destination after `--`. The remote command is
//! ONE argument after the destination; ssh hands it to the login shell on the server (intended: it is the
//! owner's own command). Nothing runs through a local shell. No tty (`-T`), stdin is closed, the run is
//! killed after [`QUICK_TIMEOUT`], and at most [`OUTPUT_CAP`] bytes of output are kept.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};

use super::argv::{destination, login_args};
use super::validate::validate;
use super::TunnelConfig;
use crate::services::tooltypes::{QuickResult, SavedCommand, TunnelSpec};

/// A quick command is killed after this long.
pub const QUICK_TIMEOUT: Duration = Duration::from_secs(20);
/// Most output kept (stdout + stderr).
pub const OUTPUT_CAP: usize = 64 * 1024;
/// Most saved quick commands per server.
pub const MAX_COMMANDS: usize = 20;
/// Longest saved quick command, in characters.
pub const MAX_COMMAND_LEN: usize = 500;
/// The probe behind the docker command: shown only on a server where this works.
pub const DOCKER_PROBE: &str = "docker ps -q";

/// Built-in quick commands: (id, name, remote command line).
pub const BUILTINS: [(&str, &str, &str); 6] = [
    ("b:uptime", "Uptime", "uptime"),
    ("b:disk", "Disk space", "df -h"),
    ("b:memory", "Memory", "free -h"),
    (
        "b:docker",
        "Docker",
        "docker ps --format 'table {{.Names}}\\t{{.Status}}\\t{{.Image}}'",
    ),
    (
        "b:failed",
        "Failed services",
        "systemctl --failed --no-pager",
    ),
    ("b:logs", "Last log lines", "journalctl -n 50 --no-pager"),
];

/// The name and the remote command line of `cmd` ("b:…" built-in or "u:<id>" saved on `spec`).
pub fn resolve(spec: &TunnelSpec, cmd: &str) -> Option<(String, String)> {
    if let Some((_, name, line)) = BUILTINS.iter().find(|(id, _, _)| *id == cmd) {
        return Some(((*name).to_owned(), (*line).to_owned()));
    }
    let id: u32 = cmd.strip_prefix("u:")?.parse().ok()?;
    spec.commands
        .iter()
        .find(|c| c.id == id)
        .map(|c| (c.name.clone(), c.command.clone()))
}

/// A saved command: name 1..=40 characters, command 1..=500 characters on one line (no control characters).
pub fn validate_command(c: &SavedCommand) -> Result<()> {
    let name = c.name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
        bail!("name must be 1 to 40 characters");
    }
    check_line(&c.command)
}

fn check_line(line: &str) -> Result<()> {
    let line = line.trim();
    if line.is_empty() {
        bail!("the command is empty");
    }
    if line.chars().count() > MAX_COMMAND_LEN {
        bail!("a command has at most {MAX_COMMAND_LEN} characters");
    }
    if line.chars().any(char::is_control) {
        bail!("a command is one line without control characters");
    }
    Ok(())
}

/// The exact `ssh` argument list that runs `remote` on the server once (never run through a local shell):
/// key-only login, no tty, a short connect timeout, the destination after `--`, then `remote` as ONE argument.
pub fn quick_argv(
    spec: &TunnelSpec,
    cfg: &TunnelConfig,
    roots: &[PathBuf],
    remote: &str,
) -> Result<Vec<String>> {
    validate(spec, roots)?;
    check_line(remote)?;
    let mut a: Vec<String> = [
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "PreferredAuthentications=publickey",
        "-o",
        "PasswordAuthentication=no",
        "-o",
        "KbdInteractiveAuthentication=no",
        "-o",
        "ConnectTimeout=10",
    ]
    .map(String::from)
    .to_vec();
    if cfg.accept_new_host_keys {
        a.extend(["-o".into(), "StrictHostKeyChecking=accept-new".into()]);
    }
    a.extend(login_args(spec));
    a.push("--".into());
    a.push(destination(spec));
    a.push(remote.trim().to_owned());
    Ok(a)
}

/// What one run produced.
#[derive(Debug, Default, PartialEq)]
pub struct Captured {
    pub output: String,
    pub truncated: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub not_found: bool,
    pub start_error: String,
    pub duration_ms: u64,
}

/// Output for the screen: ANSI escape sequences and control characters (except newline and tab) removed.
pub fn clean_output(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: ESC [ … final byte in @..~ ; other escapes: drop the next character.
            if chars.peek() == Some(&'[') {
                chars.next();
                for f in chars.by_ref() {
                    if ('@'..='~').contains(&f) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// Run `program args` with stdin closed, no shell, at most `timeout`, keeping at most `cap` bytes of
/// stdout and then stderr. The child is killed when the time is up.
pub async fn run_capped(program: &str, args: &[String], timeout: Duration, cap: usize) -> Captured {
    use tokio::io::AsyncReadExt;
    let started = Instant::now();
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Captured {
                not_found: e.kind() == std::io::ErrorKind::NotFound,
                start_error: e.to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                ..Captured::default()
            }
        }
    };
    let (out, err) = (child.stdout.take(), child.stderr.take());
    // Each stream is read up to `cap + 1` bytes (one more tells that there was more). Its pipe closes as soon as
    // that is reached, so a chatty command stops (broken pipe) instead of filling the memory or blocking.
    let read = async move {
        let ra = async move {
            let mut a = Vec::new();
            if let Some(mut o) = out {
                let _ = (&mut o).take(cap as u64 + 1).read_to_end(&mut a).await;
            }
            a
        };
        let rb = async move {
            let mut b = Vec::new();
            if let Some(mut e) = err {
                let _ = (&mut e).take(cap as u64 + 1).read_to_end(&mut b).await;
            }
            b
        };
        tokio::join!(ra, rb)
    };
    let mut result = Captured::default();
    let finished = tokio::time::timeout(timeout, async {
        let (a, b) = read.await;
        // Output cut: do not wait for the rest of it.
        let status = if a.len() > cap || b.len() > cap {
            let _ = child.start_kill();
            child.wait().await
        } else {
            child.wait().await
        };
        (a, b, status)
    })
    .await;
    let (a, b) = match finished {
        Ok((a, b, status)) => {
            result.exit_code = status.ok().and_then(|s| s.code());
            (a, b)
        }
        Err(_) => {
            result.timed_out = true;
            let _ = child.start_kill();
            let _ = child.wait().await;
            (Vec::new(), Vec::new())
        }
    };
    let mut all = a;
    if !b.is_empty() {
        if !all.is_empty() && !all.ends_with(b"\n") {
            all.push(b'\n');
        }
        all.extend_from_slice(&b);
    }
    if all.len() > cap {
        all.truncate(cap);
        result.truncated = true;
    }
    result.output = clean_output(&all);
    result.duration_ms = started.elapsed().as_millis() as u64;
    result
}

/// The finished result for the screen.
pub fn to_result(server: u64, cmd: &str, title: &str, c: Captured) -> QuickResult {
    let error = if c.not_found {
        super::NOT_AVAILABLE.to_owned()
    } else if !c.start_error.is_empty() {
        format!("cannot start ssh: {}", c.start_error)
    } else if c.timed_out {
        format!("timed out after {} s", QUICK_TIMEOUT.as_secs())
    } else if c.exit_code == Some(255) {
        // ssh's own failure (no route, key refused, unknown host): its last line says why.
        let line = super::clean_error(&c.output);
        if line.is_empty() {
            "ssh could not connect".to_owned()
        } else {
            line
        }
    } else {
        String::new()
    };
    QuickResult {
        server,
        cmd: cmd.to_owned(),
        title: title.to_owned(),
        running: false,
        output: c.output,
        truncated: c.truncated,
        exit_code: c.exit_code,
        duration_ms: c.duration_ms,
        error,
    }
}
