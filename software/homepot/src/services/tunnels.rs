//! SSH tunnel & port-forward launcher (Tools tab).
//!
//! Saved entries live in `<data_dir>/state/tunnels.json`. Starting one runs `ssh -N …` as a child with the argument
//! list built here (no shell, no passwords: key files or the agent only, `BatchMode=yes`). Every field is validated
//! first: values may not start with `-`, contain whitespace or control characters, and a forward may only listen on a
//! non-loopback address when the entry has `expose: true`.
//!
//! `Command::TunnelSave(spec)` / `TunnelStart{id}` / `TunnelStop{id}` / `TunnelDelete{id}` / `TunnelsRefresh`,
//! `Event::Tunnels(Vec<TunnelView>)`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{ForwardSpec, TunnelSpec, TunnelView};
use crate::services::ServiceState;

pub const MAX_TUNNELS: usize = 30;
pub const MAX_FORWARDS: usize = 8;
const NOT_AVAILABLE: &str = "ssh is not available on this machine";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TunnelConfig {
    /// Add `StrictHostKeyChecking=accept-new` (trust a host on first contact). Off: the host must be in known_hosts.
    pub accept_new_host_keys: bool,
}

// ---------------------------------------------------------------------------------------------------- validation

fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn valid_host(h: &str) -> bool {
    plain(h)
        && h.len() <= 253
        && !h.starts_with('.')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
}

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
    if spec.forwards.is_empty() || spec.forwards.len() > MAX_FORWARDS {
        bail!("an entry needs 1 to {MAX_FORWARDS} forwards");
    }
    if !valid_key_path(&spec.key_path, roots) {
        bail!("key file must be a plain absolute path inside ~/.ssh or the data folder's ssh/ directory");
    }
    for f in &spec.forwards {
        forward_args(f, spec.expose)?;
    }
    Ok(())
}

/// The exact `ssh` argument list (never run through a shell).
pub fn build_argv(spec: &TunnelSpec, cfg: &TunnelConfig, roots: &[PathBuf]) -> Result<Vec<String>> {
    validate(spec, roots)?;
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
    a.extend([
        "-p".into(),
        if spec.port == 0 { 22 } else { spec.port }.to_string(),
    ]);
    if !spec.key_path.is_empty() {
        a.extend([
            "-i".into(),
            spec.key_path.clone(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
        ]);
    }
    for f in &spec.forwards {
        a.extend(forward_args(f, spec.expose)?);
    }
    a.push("--".into());
    a.push(if spec.user.is_empty() {
        spec.host.clone()
    } else {
        format!("{}@{}", spec.user, spec.host)
    });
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

// ---------------------------------------------------------------------------------------------------- service

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    tunnels: Vec<TunnelSpec>,
}

struct Running {
    pid: Option<u32>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

pub struct TunnelService {
    bus: Bus,
    path: PathBuf,
    cfg: TunnelConfig,
    roots: Vec<PathBuf>,
    stored: Mutex<Stored>,
    running: Arc<Mutex<HashMap<u64, Running>>>,
    errors: Arc<Mutex<HashMap<u64, String>>>,
    rt: tokio::runtime::Handle,
}

impl TunnelService {
    pub fn new_in(
        bus: Bus,
        config: &crate::config::Config,
        data_dir: &Path,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let path = data_dir.join("state").join("tunnels.json");
        let stored: Stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut roots = vec![data_dir.join("ssh")];
        if let Some(h) = dirs::home_dir() {
            roots.push(h.join(".ssh"));
        }
        Self {
            bus,
            path,
            cfg: config.section("tunnels"),
            roots,
            stored: Mutex::new(stored),
            running: Default::default(),
            errors: Default::default(),
            rt,
        }
    }

    fn persist(&self, s: &Stored) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(s) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn list(&self) -> Vec<TunnelView> {
        let run = self.running.lock().unwrap();
        let errs = self.errors.lock().unwrap();
        self.stored
            .lock()
            .unwrap()
            .tunnels
            .iter()
            .map(|t| TunnelView {
                spec: t.clone(),
                running: run.contains_key(&t.id),
                pid: run.get(&t.id).and_then(|r| r.pid),
                last_error: errs.get(&t.id).cloned().unwrap_or_default(),
            })
            .collect()
    }

    /// Publish the list. While the privacy lock is closed the list goes out empty (hosts, users and key paths stay hidden).
    pub fn emit(&self) {
        let list = if crate::services::lock::allowed(crate::services::lock::Area::Tunnels) {
            self.list()
        } else {
            Vec::new()
        };
        self.bus.emit(Event::Tunnels(list));
    }

    /// Add (id 0) or edit (existing id). Returns the saved entry.
    pub fn save(&self, mut spec: TunnelSpec) -> Result<TunnelSpec> {
        spec.name = spec.name.trim().to_owned();
        spec.host = spec.host.trim().to_owned();
        spec.user = spec.user.trim().to_owned();
        spec.key_path = spec.key_path.trim().to_owned();
        if spec.port == 0 {
            spec.port = 22;
        }
        validate(&spec, &self.roots)?;
        let saved = {
            let mut g = self.stored.lock().unwrap();
            if spec.id == 0 {
                if g.tunnels.len() >= MAX_TUNNELS {
                    bail!("too many saved tunnels");
                }
                g.next_id = g.next_id.max(1);
                spec.id = g.next_id;
                g.next_id += 1;
                g.tunnels.push(spec.clone());
            } else {
                if self.running.lock().unwrap().contains_key(&spec.id) {
                    bail!("stop the tunnel before editing it");
                }
                let Some(slot) = g.tunnels.iter_mut().find(|t| t.id == spec.id) else {
                    bail!("no such tunnel")
                };
                *slot = spec.clone();
            }
            self.persist(&g);
            spec
        };
        self.emit();
        Ok(saved)
    }

    pub fn delete(&self, id: u64) -> Result<bool> {
        self.stop(id);
        let removed = {
            let mut g = self.stored.lock().unwrap();
            let before = g.tunnels.len();
            g.tunnels.retain(|t| t.id != id);
            let removed = g.tunnels.len() != before;
            if removed {
                self.persist(&g);
            }
            removed
        };
        self.errors.lock().unwrap().remove(&id);
        self.emit();
        Ok(removed)
    }

    pub fn start(&self, id: u64) -> Result<()> {
        let spec = self
            .stored
            .lock()
            .unwrap()
            .tunnels
            .iter()
            .find(|t| t.id == id)
            .cloned();
        let Some(spec) = spec else {
            bail!("no such tunnel")
        };
        let argv = build_argv(&spec, &self.cfg, &self.roots)?;
        if !spec.key_path.is_empty() && !Path::new(&spec.key_path).is_file() {
            self.set_error(id, "key file not found");
            bail!("key file not found");
        }
        self.launch(id, "ssh", argv)
    }

    fn set_error(&self, id: u64, msg: &str) {
        self.errors.lock().unwrap().insert(id, msg.to_owned());
        self.emit();
    }

    fn launch(&self, id: u64, program: &str, argv: Vec<String>) -> Result<()> {
        if self.running.lock().unwrap().contains_key(&id) {
            bail!("already running");
        }
        let _guard = self.rt.enter();
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(&argv)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    NOT_AVAILABLE.to_owned()
                } else {
                    format!("cannot start ssh: {e}")
                };
                self.set_error(id, &msg);
                bail!("{msg}");
            }
        };
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        self.running.lock().unwrap().insert(
            id,
            Running {
                pid: child.id(),
                stop: Some(tx),
            },
        );
        self.errors.lock().unwrap().remove(&id);
        self.emit();
        let (running, errors, bus) = (self.running.clone(), self.errors.clone(), self.bus.clone());
        let stderr = child.stderr.take();
        let list_bus = (self.bus.clone(), self.stored_snapshot_fn());
        self.rt.spawn(async move {
            use tokio::io::AsyncReadExt;
            let err_task = tokio::spawn(async move {
                let mut text = String::new();
                if let Some(mut e) = stderr {
                    let mut buf = Vec::new();
                    let _ = (&mut e).take(8192).read_to_end(&mut buf).await;
                    text = String::from_utf8_lossy(&buf).into_owned();
                }
                text
            });
            let mut stopped = false;
            let status = tokio::select! {
                s = child.wait() => s,
                _ = rx => { stopped = true; let _ = child.kill().await; child.wait().await }
            };
            let text = err_task.await.unwrap_or_default();
            running.lock().unwrap().remove(&id);
            let msg = if stopped {
                String::new()
            } else {
                let e = clean_error(&text);
                match (&status, e.is_empty()) {
                    (_, false) => e,
                    (Ok(s), true) => format!(
                        "ssh exited ({})",
                        s.code().map_or("signal".into(), |c| c.to_string())
                    ),
                    (Err(e), true) => format!("ssh failed: {e}"),
                }
            };
            if msg.is_empty() {
                errors.lock().unwrap().remove(&id);
            } else {
                errors.lock().unwrap().insert(id, msg);
            }
            bus.emit(Event::Tunnels((list_bus.1)()));
        });
        Ok(())
    }

    /// A closure rebuilding the list for the monitor task (it cannot borrow `self`).
    fn stored_snapshot_fn(&self) -> Box<dyn Fn() -> Vec<TunnelView> + Send + Sync> {
        let (stored_path, running, errors) =
            (self.path.clone(), self.running.clone(), self.errors.clone());
        Box::new(move || {
            let stored: Stored = std::fs::read_to_string(&stored_path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let run = running.lock().unwrap();
            let errs = errors.lock().unwrap();
            stored
                .tunnels
                .into_iter()
                .map(|t| TunnelView {
                    running: run.contains_key(&t.id),
                    pid: run.get(&t.id).and_then(|r| r.pid),
                    last_error: errs.get(&t.id).cloned().unwrap_or_default(),
                    spec: t,
                })
                .collect()
        })
    }

    pub fn stop(&self, id: u64) {
        let tx = self
            .running
            .lock()
            .unwrap()
            .get_mut(&id)
            .and_then(|r| r.stop.take());
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    if !crate::services::toolhub::binary_exists("ssh") {
        tracing::info!("tunnels: {NOT_AVAILABLE}");
    }
    // The list follows the lock: hidden when it closes, back when it opens.
    let mut ev = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::LockState { .. }) => st_ev.tools.tunnels.emit(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(
                    Command::TunnelSave(_)
                    | Command::TunnelStart { .. }
                    | Command::TunnelDelete { .. },
                ) if !crate::services::lock::allowed(crate::services::lock::Area::Tunnels) => {
                    st.bus.emit(Event::Toast("Unlock the HomePod first".into()));
                }
                Ok(Command::TunnelSave(spec)) => {
                    if let Err(e) = st.tools.tunnels.save(spec) {
                        st.bus.emit(Event::Toast(format!("Tunnel: {e}")));
                    }
                }
                Ok(Command::TunnelStart { id }) => {
                    if let Err(e) = st.tools.tunnels.start(id) {
                        st.bus.emit(Event::Toast(format!("Tunnel: {e}")));
                    }
                }
                Ok(Command::TunnelStop { id }) => st.tools.tunnels.stop(id),
                Ok(Command::TunnelDelete { id }) => {
                    let _ = st.tools.tunnels.delete(id);
                }
                Ok(Command::TunnelsRefresh) => st.tools.tunnels.emit(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> Vec<PathBuf> {
        vec![PathBuf::from("/home/u/.ssh"), PathBuf::from("/data/ssh")]
    }

    fn spec() -> TunnelSpec {
        TunnelSpec {
            id: 0,
            name: "NAS".into(),
            host: "nas.example.org".into(),
            user: "daniel".into(),
            port: 2222,
            forwards: vec![
                ForwardSpec {
                    kind: "local".into(),
                    bind: "8080".into(),
                    target: "localhost:80".into(),
                },
                ForwardSpec {
                    kind: "dynamic".into(),
                    bind: "127.0.0.1:1080".into(),
                    target: String::new(),
                },
                ForwardSpec {
                    kind: "remote".into(),
                    bind: "9000".into(),
                    target: "10.0.0.5:22".into(),
                },
            ],
            key_path: "/home/u/.ssh/id_ed25519".into(),
            expose: false,
        }
    }

    #[test]
    fn builds_the_exact_argv() {
        let argv = build_argv(&spec(), &TunnelConfig::default(), &roots()).unwrap();
        let want: Vec<&str> = vec![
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
            "-p",
            "2222",
            "-i",
            "/home/u/.ssh/id_ed25519",
            "-o",
            "IdentitiesOnly=yes",
            "-L",
            "127.0.0.1:8080:localhost:80",
            "-D",
            "127.0.0.1:1080",
            "-R",
            "127.0.0.1:9000:10.0.0.5:22",
            "--",
            "daniel@nas.example.org",
        ];
        assert_eq!(argv, want);
        let cfg = TunnelConfig {
            accept_new_host_keys: true,
        };
        assert!(build_argv(&spec(), &cfg, &roots())
            .unwrap()
            .join(" ")
            .contains("StrictHostKeyChecking=accept-new"));
    }

    #[test]
    fn rejects_option_injection_and_odd_characters() {
        for bad in [
            "-oProxyCommand=x",
            "host name",
            "host\n",
            "ho;st",
            "a$b",
            "",
            ".hidden",
        ] {
            let mut s = spec();
            s.host = bad.into();
            assert!(validate(&s, &roots()).is_err(), "host {bad:?}");
        }
        let mut s = spec();
        s.user = "-l root".into();
        assert!(validate(&s, &roots()).is_err());
        s = spec();
        s.forwards[0].target = "-oFoo:80".into();
        assert!(validate(&s, &roots()).is_err());
        s = spec();
        s.forwards[0].target = "host:80 -R x".into();
        assert!(validate(&s, &roots()).is_err());
        s = spec();
        s.forwards[0].bind = "8080 -x".into();
        assert!(validate(&s, &roots()).is_err());
        s = spec();
        s.forwards[1].target = "x:1".into();
        assert!(validate(&s, &roots()).is_err(), "dynamic with a target");
        s = spec();
        s.forwards[0].kind = "bogus".into();
        assert!(validate(&s, &roots()).is_err());
        s = spec();
        s.forwards.clear();
        assert!(validate(&s, &roots()).is_err());
        s = spec();
        s.name = "bad\u{7}".into();
        assert!(validate(&s, &roots()).is_err());
    }

    #[test]
    fn key_paths_are_confined() {
        let r = roots();
        assert!(valid_key_path("", &r));
        assert!(valid_key_path("/home/u/.ssh/id", &r));
        assert!(valid_key_path("/data/ssh/k", &r));
        for bad in [
            "/etc/shadow",
            "relative/key",
            "/home/u/.ssh/../../etc/passwd",
            "-i/home/u/.ssh/x",
            "/home/u/.ssh/a b",
            "/home/u/.sshx/k",
        ] {
            assert!(!valid_key_path(bad, &r), "{bad}");
        }
    }

    #[test]
    fn non_loopback_listening_needs_expose() {
        let mut s = spec();
        s.forwards[0].bind = "0.0.0.0:8080".into();
        assert!(validate(&s, &roots()).is_err());
        s.expose = true;
        let argv = build_argv(&s, &TunnelConfig::default(), &roots()).unwrap();
        assert!(argv.contains(&"0.0.0.0:8080:localhost:80".to_string()));
        assert_eq!(parse_bind("9").unwrap(), ("127.0.0.1".into(), 9));
        assert_eq!(parse_bind("localhost:5").unwrap(), ("localhost".into(), 5));
        assert!(parse_bind("0").is_err());
        assert!(parse_bind("70000").is_err());
        assert!(parse_bind("evil.com:80").is_err());
        assert!(
            is_loopback_addr("127.0.0.2")
                && is_loopback_addr("[::1]")
                && !is_loopback_addr("192.168.1.1")
        );
    }

    #[test]
    fn error_text_is_one_clean_line() {
        assert_eq!(
            clean_error("warning x\n\nPermission denied (publickey).\n"),
            "Permission denied (publickey)."
        );
        assert_eq!(clean_error("a\u{1b}[31mb"), "a[31mb");
        assert!(clean_error(&"x".repeat(500)).len() <= 160);
    }

    #[tokio::test]
    async fn saves_persists_and_runs_a_harmless_child() {
        let dir = std::env::temp_dir().join(format!("homepot-tunnels-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let svc = TunnelService::new_in(
            bus.clone(),
            &crate::config::Config::default(),
            &dir,
            tokio::runtime::Handle::current(),
        );
        let mut s = spec();
        s.key_path = String::new();
        let saved = svc.save(s).unwrap();
        assert_eq!(saved.id, 1);
        assert_eq!(
            svc.save(TunnelSpec {
                id: 99,
                ..saved.clone()
            })
            .unwrap_err()
            .to_string(),
            "no such tunnel"
        );
        let again = TunnelService::new_in(
            bus.clone(),
            &crate::config::Config::default(),
            &dir,
            tokio::runtime::Handle::current(),
        );
        assert_eq!(again.list().len(), 1);

        // Not ssh: a harmless long sleep stands in for the child process.
        svc.launch(1, "/bin/sleep", vec!["30".into()]).unwrap();
        assert!(svc.list()[0].running && svc.list()[0].pid.is_some());
        assert!(svc.launch(1, "/bin/sleep", vec!["30".into()]).is_err());
        assert!(svc.save(saved.clone()).is_err(), "no edit while running");
        svc.stop(1);
        for _ in 0..100 {
            if !svc.list()[0].running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!svc.list()[0].running);
        assert_eq!(svc.list()[0].last_error, "");

        // A child that exits on its own reports why.
        svc.launch(
            1,
            "/bin/sh",
            vec![
                "-c".into(),
                "echo 'Permission denied (publickey).' >&2; exit 255".into(),
            ],
        )
        .unwrap();
        for _ in 0..100 {
            if !svc.list()[0].running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(svc.list()[0].last_error, "Permission denied (publickey).");
        assert!(svc.launch(1, "/nonexistent/ssh", vec![]).is_err());
        assert_eq!(svc.list()[0].last_error, NOT_AVAILABLE);
        assert!(svc.delete(1).unwrap());
        assert!(svc.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
