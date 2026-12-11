//! SSH tool: the saved servers, the editor (name, user@host, port, an optional port forward), and opening the
//! terminal running ssh to a server.

use super::*;

pub(super) fn forward_text(f: &ForwardSpec) -> String {
    match f.kind.as_str() {
        "remote" => format!("R {} -> {}", f.bind, f.target),
        "dynamic" => format!("D {}", f.bind),
        _ => format!("L {} -> {}", f.bind, f.target),
    }
}

/// Build a server entry from the form fields (`editing` keeps the key path, expose flag and further forwards of an
/// edit). The forward is optional: empty BIND and TARGET mean none.
#[allow(clippy::too_many_arguments)] // each argument is one independent field of the call; a parameter struct would only rename them
pub fn build_spec(
    editing: &TunnelSpec,
    name: &str,
    host: &str,
    user: &str,
    port: &str,
    kind: &str,
    bind: &str,
    dest: &str,
) -> Result<TunnelSpec, String> {
    let name = name.trim();
    let host = host.trim();
    if name.is_empty() {
        return Err("Give the server a name".into());
    }
    if host.is_empty() {
        return Err("The host is missing".into());
    }
    let port = if port.trim().is_empty() {
        22
    } else {
        port.trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or("Port must be 1 to 65535")?
    };
    let dest = dest.trim();
    let mut spec = editing.clone();
    spec.name = name.into();
    spec.host = host.into();
    spec.user = user.trim().into();
    spec.port = port;
    if bind.trim().is_empty() && dest.is_empty() {
        // No port forward: a plain server for the terminal.
        if !spec.forwards.is_empty() {
            spec.forwards.remove(0);
        }
        return Ok(spec);
    }
    if bind.trim().is_empty() {
        return Err("The bind port is missing".into());
    }
    if kind != "dynamic" && !dest.contains(':') {
        return Err("Target must look like host:port".into());
    }
    let fwd = ForwardSpec {
        kind: kind.into(),
        bind: bind.trim().into(),
        target: if kind == "dynamic" {
            String::new()
        } else {
            dest.into()
        },
    };
    if spec.forwards.is_empty() {
        spec.forwards.push(fwd);
    } else {
        spec.forwards[0] = fwd;
    }
    Ok(spec)
}

impl ToolsUi {
    pub(super) fn apply_tunnels(&mut self, w: &MainWindow, list: Vec<TunnelView>) {
        let t = w.global::<Tools>();
        let rows: Vec<TunnelRowUi> = list
            .iter()
            .map(|v| {
                let s = &v.spec;
                let who = if s.user.is_empty() {
                    s.host.clone()
                } else {
                    format!("{}@{}", s.user, s.host)
                };
                TunnelRowUi {
                    id: ss(s.id.to_string()),
                    name: ss(&s.name),
                    route: ss(format!("{who}:{}", if s.port == 0 { 22 } else { s.port })),
                    fwd: ss(s.forwards.first().map(forward_text).unwrap_or_default()),
                    running: v.running,
                    error: ss(&v.last_error),
                }
            })
            .collect();
        if !list
            .iter()
            .any(|v| v.spec.id.to_string() == t.get_tn_confirm().as_str())
        {
            t.set_tn_confirm("".into());
        }
        t.set_tunnels(model(rows));
        self.tunnels = list;
        // The open quick commands follow the saved ones (or close with their server).
        self.refresh_quick(w);
    }

    pub fn tn_new(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        self.editing = TunnelSpec::default();
        t.set_tn_name("".into());
        t.set_tn_host("".into());
        t.set_tn_user("".into());
        t.set_tn_port("22".into());
        t.set_tn_kind("local".into());
        t.set_tn_bind("".into());
        t.set_tn_dest("".into());
        t.set_tn_error("".into());
        t.set_kb_target("tn-name".into());
        t.set_tn_form(true);
        Out::default()
    }

    pub fn tn_edit(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(v) = self
            .tunnels
            .iter()
            .find(|v| v.spec.id.to_string() == id)
            .cloned()
        else {
            return Out::default();
        };
        let t = w.global::<Tools>();
        let s = &v.spec;
        let f = s.forwards.first().cloned().unwrap_or_default();
        t.set_tn_name(ss(&s.name));
        t.set_tn_host(ss(&s.host));
        t.set_tn_user(ss(&s.user));
        t.set_tn_port(ss(if s.port == 0 { 22 } else { s.port }.to_string()));
        t.set_tn_kind(ss(if f.kind.is_empty() {
            "local"
        } else {
            f.kind.as_str()
        }));
        t.set_tn_bind(ss(&f.bind));
        t.set_tn_dest(ss(&f.target));
        t.set_tn_error("".into());
        t.set_kb_target("tn-name".into());
        self.editing = v.spec;
        t.set_tn_form(true);
        Out::default()
    }

    pub fn tn_cycle_kind(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let next = match t.get_tn_kind().as_str() {
            "local" => "remote",
            "remote" => "dynamic",
            _ => "local",
        };
        t.set_tn_kind(next.into());
        Out::default()
    }

    pub fn tn_save(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        match build_spec(
            &self.editing,
            &t.get_tn_name(),
            &t.get_tn_host(),
            &t.get_tn_user(),
            &t.get_tn_port(),
            &t.get_tn_kind(),
            &t.get_tn_bind(),
            &t.get_tn_dest(),
        ) {
            Ok(spec) => {
                t.set_tn_form(false);
                t.set_kb_target("".into());
                Out::cmd(Command::TunnelSave(spec))
            }
            Err(e) => {
                t.set_tn_error(ss(e));
                Out::default()
            }
        }
    }

    pub fn tn_cancel(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_tn_form(false);
        t.set_kb_target("".into());
        Out::default()
    }

    /// Open the terminal running ssh to the saved server `id` (the PIN pad first while the Terminal is locked).
    pub fn tn_connect(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(v) = self.tunnels.iter().find(|v| v.spec.id.to_string() == id) else {
            return Out::default();
        };
        let (sid, name) = (v.spec.id, v.spec.name.clone());
        if self.gated("terminal") {
            return self.ask_pin(
                w,
                "terminal",
                Some(Pending::Ssh(id.to_string())),
                daily::now_ms(),
            );
        }
        let t = w.global::<Tools>();
        t.set_tn_confirm("".into());
        t.set_tn_form(false);
        t.set_kb_target("".into());
        t.set_open(true);
        self.term_from_ssh = true;
        let (cols, rows) = self.show_terminal(w, &format!("Connecting to {name}…"));
        Out::cmd(Command::SshConnect {
            id: sid,
            cols,
            rows,
        })
    }

    pub fn tn_toggle(&mut self, id: &str) -> Out {
        let Some(v) = self.tunnels.iter().find(|v| v.spec.id.to_string() == id) else {
            return Out::default();
        };
        let id = v.spec.id;
        Out::cmd(if v.running {
            Command::TunnelStop { id }
        } else {
            Command::TunnelStart { id }
        })
    }

    /// First call asks, the second call with the same id deletes; an empty id cancels the question.
    pub fn tn_delete(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        if id.is_empty() {
            t.set_tn_confirm("".into());
            return Out::default();
        }
        if t.get_tn_confirm() != id {
            t.set_tn_confirm(ss(id));
            return Out::default();
        }
        t.set_tn_confirm("".into());
        match id.parse::<u64>() {
            Ok(id) => Out::cmd(Command::TunnelDelete { id }),
            Err(_) => Out::default(),
        }
    }
}
