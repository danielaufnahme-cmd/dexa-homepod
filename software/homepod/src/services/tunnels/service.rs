//! Saving, starting and stopping SSH servers and their port forwards as background `ssh` processes.

use std::path::Path;

use anyhow::{bail, Result};

use crate::bus::Event;
use crate::services::tooltypes::{TunnelSpec, TunnelView};

use super::commands::tidy_commands;
use super::*;

impl TunnelService {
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
                spec.commands = tidy_commands(std::mem::take(&mut spec.commands))?;
                g.tunnels.push(spec.clone());
            } else {
                if self.running.lock().unwrap().contains_key(&spec.id) {
                    bail!("stop the tunnel before editing it");
                }
                let Some(slot) = g.tunnels.iter_mut().find(|t| t.id == spec.id) else {
                    bail!("no such tunnel")
                };
                // Saved commands change only through `save_command` / `delete_command` (an edit from the
                // web panel or an older client does not carry them).
                spec.commands = slot.commands.clone();
                *slot = spec.clone();
                self.docker.lock().unwrap().remove(&spec.id);
            }
            self.persist(&g);
            spec
        };
        self.emit();
        Ok(saved)
    }

    /// Remove a server (stopping its forwards). `Ok(false)` = no such server.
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

    /// The `ssh` arguments of an interactive session to the saved server `id` (for the terminal).
    pub fn session_argv(&self, id: u64) -> Result<Vec<String>> {
        let spec = self
            .stored
            .lock()
            .unwrap()
            .tunnels
            .iter()
            .find(|t| t.id == id)
            .cloned();
        let Some(spec) = spec else {
            bail!("no such server")
        };
        let argv = session_argv(&spec, &self.cfg, &self.roots)?;
        if !spec.key_path.is_empty() && !Path::new(&spec.key_path).is_file() {
            bail!("key file not found");
        }
        Ok(argv)
    }

    /// Start the port forwards of server `id` as a background `ssh`.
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

    pub(super) fn launch(&self, id: u64, program: &str, argv: Vec<String>) -> Result<()> {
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

    pub(super) fn spec(&self, id: u64) -> Option<TunnelSpec> {
        self.stored
            .lock()
            .unwrap()
            .tunnels
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    /// Stop the running forwards of server `id`.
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
