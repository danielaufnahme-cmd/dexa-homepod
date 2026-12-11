//! SSH quick commands (ui/term.slint `QuickView` / `QuickForm`): the built-in and saved commands of one server,
//! one tap runs one (`Command::SshQuickRun`), the result panel shows its output, exit code and time.
//! The UI only ever sends command ids; the service looks the command line up in the saved entry.

use super::*;
use crate::services::tunnels::quick::BUILTINS;

/// "exit 0 · 0.4 s" / "timed out after 20 s" for the result header.
pub fn quick_meta(r: &QuickResult) -> String {
    let secs = format!("{:.1} s", r.duration_ms as f64 / 1000.0);
    if !r.error.is_empty() {
        return r.error.clone();
    }
    match r.exit_code {
        Some(code) => format!("exit {code}  ·  {secs}"),
        None => format!("no exit code  ·  {secs}"),
    }
}

/// The command rows of `spec`: built-ins (docker only where it works), then the saved ones.
pub fn quick_rows(spec: &TunnelSpec, docker_ok: bool) -> Vec<QuickCmdUi> {
    let mut rows: Vec<QuickCmdUi> = BUILTINS
        .iter()
        .filter(|(id, _, _)| *id != "b:docker" || docker_ok)
        .map(|(id, name, line)| QuickCmdUi {
            id: ss(id),
            name: ss(name),
            line: ss(line),
            saved: false,
        })
        .collect();
    rows.extend(spec.commands.iter().map(|c| QuickCmdUi {
        id: ss(format!("u:{}", c.id)),
        name: ss(&c.name),
        line: ss(&c.command),
        saved: true,
    }));
    rows
}

impl ToolsUi {
    fn qc_spec(&self, w: &MainWindow) -> Option<TunnelSpec> {
        let id = w.global::<Tools>().get_qc_server();
        self.tunnels
            .iter()
            .find(|v| v.spec.id.to_string() == id.as_str())
            .map(|v| v.spec.clone())
    }

    /// Open the quick commands of server `id` (asks once per session whether docker works there).
    pub fn tn_quick(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(spec) = self
            .tunnels
            .iter()
            .find(|v| v.spec.id.to_string() == id)
            .map(|v| v.spec.clone())
        else {
            return Out::default();
        };
        let t = w.global::<Tools>();
        let who = if spec.user.is_empty() {
            spec.host.clone()
        } else {
            format!("{}@{}", spec.user, spec.host)
        };
        t.set_tn_confirm("".into());
        t.set_qc_server(ss(id));
        t.set_qc_title(ss(&spec.name));
        t.set_qc_route(ss(who));
        t.set_qc_sel("".into());
        t.set_qc_running(false);
        t.set_qc_out("".into());
        t.set_qc_form(false);
        t.set_kb_target("".into());
        let known = self.qc_docker.get(&spec.id).copied();
        t.set_qc_cmds(model(quick_rows(&spec, known == Some(true))));
        if known.is_none() {
            return Out::cmd(Command::SshQuickProbe { id: spec.id });
        }
        Out::default()
    }

    /// The saved list changed: redraw the rows of the open server, or close when it is gone.
    pub(super) fn refresh_quick(&mut self, w: &MainWindow) {
        let t = w.global::<Tools>();
        if t.get_qc_server().is_empty() {
            return;
        }
        match self.qc_spec(w) {
            Some(spec) => {
                let docker = self.qc_docker.get(&spec.id).copied() == Some(true);
                t.set_qc_cmds(model(quick_rows(&spec, docker)));
                t.set_qc_title(ss(&spec.name));
            }
            None => {
                t.set_qc_server("".into());
                t.set_qc_form(false);
            }
        }
    }

    pub(super) fn apply_docker(&mut self, w: &MainWindow, id: u64, ok: bool) {
        self.qc_docker.insert(id, ok);
        if w.global::<Tools>().get_qc_server() == id.to_string().as_str() {
            self.refresh_quick(w);
        }
    }

    pub(super) fn apply_quick(&mut self, w: &MainWindow, r: QuickResult) {
        let t = w.global::<Tools>();
        // Only the result the screen waits for (another server's late answer is dropped).
        if t.get_qc_server() != r.server.to_string().as_str() || t.get_qc_sel() != r.cmd.as_str() {
            return;
        }
        if !r.title.is_empty() {
            t.set_qc_result_title(ss(&r.title));
        }
        t.set_qc_running(r.running);
        if r.running {
            return;
        }
        let mut out = r.output.trim_end().to_owned();
        if r.truncated {
            out.push_str("\n… output cut at 64 KB");
        }
        t.set_qc_out(ss(out));
        t.set_qc_meta(ss(quick_meta(&r)));
        t.set_qc_failed(!r.error.is_empty() || r.exit_code != Some(0));
        t.set_qc_rev(t.get_qc_rev().wrapping_add(1));
    }

    /// Run command `cmd` ("b:uptime", "u:3") on the open server.
    pub fn qc_run(&mut self, w: &MainWindow, cmd: &str) -> Out {
        let t = w.global::<Tools>();
        if t.get_qc_running() {
            return Out::toast("A command is still running");
        }
        let Some(spec) = self.qc_spec(w) else {
            return Out::default();
        };
        let Some(row) = t.get_qc_cmds().iter().find(|c| c.id.as_str() == cmd) else {
            return Out::default();
        };
        t.set_qc_sel(ss(cmd));
        t.set_qc_result_title(row.name.clone());
        t.set_qc_line(row.line.clone());
        t.set_qc_running(true);
        t.set_qc_out("".into());
        t.set_qc_meta("".into());
        Out::cmd(Command::SshQuickRun {
            id: spec.id,
            cmd: cmd.into(),
        })
    }

    pub fn qc_rerun(&mut self, w: &MainWindow) -> Out {
        let sel = w.global::<Tools>().get_qc_sel().to_string();
        if sel.is_empty() {
            return Out::default();
        }
        self.qc_run(w, &sel)
    }

    pub fn qc_close(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_qc_server("".into());
        t.set_qc_form(false);
        t.set_kb_target("".into());
        Out::default()
    }

    /// "Terminal": the interactive ssh session to the same server (the PIN first while the Terminal is locked).
    pub fn qc_terminal(&mut self, w: &MainWindow) -> Out {
        let id = w.global::<Tools>().get_qc_server().to_string();
        self.tn_connect(w, &id)
    }

    pub fn qc_new(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_qc_edit("".into());
        t.set_qc_name("".into());
        t.set_qc_cmd("".into());
        t.set_qc_error("".into());
        t.set_qc_confirm(false);
        t.set_kb_target("qc-name".into());
        t.set_qc_form(true);
        Out::default()
    }

    pub fn qc_edit_cmd(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(spec) = self.qc_spec(w) else {
            return Out::default();
        };
        let Some(c) = id
            .strip_prefix("u:")
            .and_then(|n| n.parse::<u32>().ok())
            .and_then(|n| spec.commands.iter().find(|c| c.id == n))
        else {
            return Out::default();
        };
        let t = w.global::<Tools>();
        t.set_qc_edit(ss(id));
        t.set_qc_name(ss(&c.name));
        t.set_qc_cmd(ss(&c.command));
        t.set_qc_error("".into());
        t.set_qc_confirm(false);
        t.set_kb_target("qc-cmd".into());
        t.set_qc_form(true);
        Out::default()
    }

    pub fn qc_save(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let Some(spec) = self.qc_spec(w) else {
            return Out::default();
        };
        let cmd_id = t
            .get_qc_edit()
            .strip_prefix("u:")
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0);
        let c = SavedCommand {
            id: cmd_id,
            name: t.get_qc_name().trim().to_owned(),
            command: t.get_qc_cmd().trim().to_owned(),
        };
        if let Err(e) = crate::services::tunnels::quick::validate_command(&c) {
            let msg = e.to_string();
            t.set_qc_error(ss(if c.name.is_empty() {
                "Give the command a name".to_owned()
            } else if c.command.is_empty() {
                "The command is missing".to_owned()
            } else {
                msg
            }));
            return Out::default();
        }
        t.set_qc_form(false);
        t.set_kb_target("".into());
        Out::cmd(Command::SshCommandSave {
            id: spec.id,
            command: c,
        })
    }

    pub fn qc_cancel(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_qc_form(false);
        t.set_qc_confirm(false);
        t.set_kb_target("".into());
        Out::default()
    }

    /// First call asks ("Delete?"), the second deletes the saved command being edited.
    pub fn qc_delete(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let Some(spec) = self.qc_spec(w) else {
            return Out::default();
        };
        let Some(cmd) = t
            .get_qc_edit()
            .strip_prefix("u:")
            .and_then(|n| n.parse::<u32>().ok())
        else {
            return Out::default();
        };
        if !t.get_qc_confirm() {
            t.set_qc_confirm(true);
            return Out::default();
        }
        t.set_qc_confirm(false);
        t.set_qc_form(false);
        t.set_kb_target("".into());
        if t.get_qc_sel() == t.get_qc_edit() {
            t.set_qc_sel("".into());
        }
        Out::cmd(Command::SshCommandDelete { id: spec.id, cmd })
    }
}
