//! The owner's saved quick commands of a server and running them (or the docker probe) over ssh.

use std::path::Path;

use anyhow::{bail, Result};

use crate::bus::Event;
use crate::services::tooltypes::{QuickResult, SavedCommand, TunnelSpec};

use super::*;

impl TunnelService {
    /// Add (command id 0) or change one saved quick command of server `id`. Returns the saved command.
    pub fn save_command(&self, id: u64, mut c: SavedCommand) -> Result<SavedCommand> {
        c.name = c.name.trim().to_owned();
        c.command = c.command.trim().to_owned();
        quick::validate_command(&c)?;
        let saved = {
            let mut g = self.stored.lock().unwrap();
            let Some(t) = g.tunnels.iter_mut().find(|t| t.id == id) else {
                bail!("no such server")
            };
            if c.id == 0 {
                if t.commands.len() >= quick::MAX_COMMANDS {
                    bail!(
                        "a server has at most {} saved commands",
                        quick::MAX_COMMANDS
                    );
                }
                c.id = t.commands.iter().map(|x| x.id).max().unwrap_or(0) + 1;
                t.commands.push(c.clone());
            } else {
                let Some(slot) = t.commands.iter_mut().find(|x| x.id == c.id) else {
                    bail!("no such command")
                };
                *slot = c.clone();
            }
            self.persist(&g);
            c
        };
        self.emit();
        Ok(saved)
    }

    /// Remove saved command `cmd` of server `id`. `Ok(false)` = not found.
    pub fn delete_command(&self, id: u64, cmd: u32) -> Result<bool> {
        let removed = {
            let mut g = self.stored.lock().unwrap();
            let Some(t) = g.tunnels.iter_mut().find(|t| t.id == id) else {
                bail!("no such server")
            };
            let before = t.commands.len();
            t.commands.retain(|c| c.id != cmd);
            let removed = t.commands.len() != before;
            if removed {
                self.persist(&g);
            }
            removed
        };
        self.emit();
        Ok(removed)
    }

    /// The `ssh` arguments that run `remote` once on server `id` (see [`quick::quick_argv`]).
    fn quick_argv_for(&self, spec: &TunnelSpec, remote: &str) -> Result<Vec<String>> {
        let argv = quick::quick_argv(spec, &self.cfg, &self.roots, remote)?;
        if !spec.key_path.is_empty() && !Path::new(&spec.key_path).is_file() {
            bail!("key file not found");
        }
        Ok(argv)
    }

    /// Run quick command `cmd` ("b:uptime", "u:3") on server `id` in the background: `Event::SshQuick` with
    /// `running: true` now, the output when it is done.
    pub fn run_quick(&self, id: u64, cmd: &str) -> Result<()> {
        let Some(spec) = self.spec(id) else {
            bail!("no such server")
        };
        let Some((title, line)) = quick::resolve(&spec, cmd) else {
            bail!("no such command")
        };
        let argv = self.quick_argv_for(&spec, &line)?;
        if !self.quick_busy.lock().unwrap().insert(id) {
            bail!("a command is still running on this server");
        }
        self.bus.emit(Event::SshQuick(QuickResult {
            server: id,
            cmd: cmd.to_owned(),
            title: title.clone(),
            running: true,
            ..QuickResult::default()
        }));
        let (bus, busy, cmd) = (self.bus.clone(), self.quick_busy.clone(), cmd.to_owned());
        self.rt.spawn(async move {
            let got =
                quick::run_capped("ssh", &argv, quick::QUICK_TIMEOUT, quick::OUTPUT_CAP).await;
            busy.lock().unwrap().remove(&id);
            bus.emit(Event::SshQuick(quick::to_result(id, &cmd, &title, got)));
        });
        Ok(())
    }

    /// Does `docker ps` work on server `id`? Asked once per session; `Event::SshDocker` answers.
    pub fn probe_docker(&self, id: u64) -> Result<()> {
        if let Some(ok) = self.docker.lock().unwrap().get(&id).copied() {
            self.bus.emit(Event::SshDocker { id, ok });
            return Ok(());
        }
        let Some(spec) = self.spec(id) else {
            bail!("no such server")
        };
        let argv = self.quick_argv_for(&spec, quick::DOCKER_PROBE)?;
        let (bus, docker) = (self.bus.clone(), self.docker.clone());
        self.rt.spawn(async move {
            let got = quick::run_capped("ssh", &argv, quick::QUICK_TIMEOUT, 4096).await;
            let ok = got.exit_code == Some(0);
            // A connection problem says nothing about docker: ask again next time.
            if got.exit_code.is_some_and(|c| c != 255) {
                docker.lock().unwrap().insert(id, ok);
            }
            bus.emit(Event::SshDocker { id, ok });
        });
        Ok(())
    }
}

/// Saved commands of a new entry: checked, numbered 1, 2, …
pub(super) fn tidy_commands(list: Vec<SavedCommand>) -> Result<Vec<SavedCommand>> {
    if list.len() > quick::MAX_COMMANDS {
        bail!(
            "a server has at most {} saved commands",
            quick::MAX_COMMANDS
        );
    }
    list.into_iter()
        .enumerate()
        .map(|(i, mut c)| {
            c.name = c.name.trim().to_owned();
            c.command = c.command.trim().to_owned();
            quick::validate_command(&c)?;
            c.id = i as u32 + 1;
            Ok(c)
        })
        .collect()
}
