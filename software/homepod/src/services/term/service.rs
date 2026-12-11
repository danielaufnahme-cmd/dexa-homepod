//! The terminal service: one optional PTY session, its commands and the bus listener (`Term*` commands).

use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::TermScreen;
use crate::services::ServiceState;

use super::pty::set_winsize;
use super::reader::{kill_session, run_reader};
use super::*;

pub(super) struct Session {
    pub(super) gen: u64,
    pub(super) master: std::fs::File,
    pub(super) pid: i32,
    pub(super) screen: Arc<Mutex<Screen>>,
    pub(super) offset: Arc<Mutex<usize>>,
    pub(super) last_input: Arc<Mutex<Instant>>,
    pub(super) alive: Arc<AtomicBool>,
}

/// The terminal service: at most one open session at a time.
pub struct TermService {
    bus: Bus,
    cfg: TermConfig,
    inner: Arc<Mutex<Option<Session>>>,
    gen: Mutex<u64>,
}

impl TermService {
    /// A closed service using `[terminal]` from `config`.
    pub fn new(bus: Bus, config: &crate::config::Config) -> Self {
        Self {
            bus,
            cfg: config.section("terminal"),
            inner: Arc::new(Mutex::new(None)),
            gen: Mutex::new(0),
        }
    }

    /// Is a session running?
    pub fn is_open(&self) -> bool {
        self.inner.lock().unwrap().is_some()
    }

    fn shell(&self) -> String {
        Some(self.cfg.shell.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("SHELL")
                    .ok()
                    .filter(|s| std::path::Path::new(s).is_file())
            })
            .unwrap_or_else(|| "/bin/sh".into())
    }

    /// Tell the screen the session ended, with `note` as the reason.
    pub fn emit_closed(&self, note: &str) {
        self.bus.emit(Event::TermOutput(TermScreen {
            open: false,
            note: note.into(),
            ..Default::default()
        }));
    }

    /// Send the current terminal screen (or the closed state) to the UI.
    pub fn emit_state(&self) {
        let g = self.inner.lock().unwrap();
        match g.as_ref() {
            Some(s) => {
                let off = *s.offset.lock().unwrap();
                self.bus.emit(Event::TermOutput(
                    s.screen.lock().unwrap().view(off, true, ""),
                ));
            }
            None => self.emit_closed(""),
        }
    }

    /// Open the user's shell (or re-send the screen if a session already runs).
    pub fn open(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        if !self.cfg.enabled {
            self.emit_closed("terminal is disabled in the config");
            anyhow::bail!("terminal is disabled");
        }
        if self.is_open() {
            self.emit_state();
            return Ok(());
        }
        let home = dirs::home_dir();
        self.open_program(
            &self.shell(),
            &["-i".to_owned()],
            cols,
            rows,
            home.as_deref(),
        )
    }

    /// Open the terminal running `ssh` with `argv` (built by `tunnels::session_argv`). A session that is still open is
    /// closed first.
    pub fn open_ssh(&self, argv: &[String], cols: u16, rows: u16) -> anyhow::Result<()> {
        if !self.cfg.enabled {
            self.emit_closed("terminal is disabled in the config");
            anyhow::bail!("terminal is disabled");
        }
        let old = self.inner.lock().unwrap().take();
        if let Some(s) = old {
            kill_session(s.pid, &s.alive);
        }
        let home = dirs::home_dir();
        self.open_program("ssh", argv, cols, rows, home.as_deref())
    }

    /// Start any program on the terminal (the shell, ssh, or a harmless child in tests).
    pub fn open_program(
        &self,
        program: &str,
        args: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
    ) -> anyhow::Result<()> {
        let (cols, rows) = (
            cols.clamp(MIN_COLS, MAX_COLS),
            rows.clamp(MIN_ROWS, MAX_ROWS),
        );
        let pty = match spawn_pty(program, args, cols, rows, cwd) {
            Ok(p) => p,
            Err(e) => {
                self.emit_closed(if program == "ssh" {
                    "ssh is not available on this machine"
                } else {
                    "no shell"
                });
                anyhow::bail!("cannot start {program}: {e}");
            }
        };
        let gen = {
            let mut g = self.gen.lock().unwrap();
            *g += 1;
            *g
        };
        let screen = Arc::new(Mutex::new(Screen::new(cols, rows)));
        let offset = Arc::new(Mutex::new(0usize));
        let last_input = Arc::new(Mutex::new(Instant::now()));
        let alive = Arc::new(AtomicBool::new(true));
        let pid = pty.child.id() as i32;
        let reader = pty.master.try_clone()?;
        let writer = pty.master.try_clone()?;
        *self.inner.lock().unwrap() = Some(Session {
            gen,
            master: pty.master,
            pid,
            screen: screen.clone(),
            offset: offset.clone(),
            last_input: last_input.clone(),
            alive: alive.clone(),
        });
        let bus = self.bus.clone();
        let idle = Duration::from_secs(self.cfg.idle_timeout_s.max(10));
        let slot = self.inner.clone();
        let mut child = pty.child;
        std::thread::Builder::new()
            .name("homepod-term".into())
            .spawn(move || {
                run_reader(
                    reader, writer, &mut child, screen, offset, last_input, alive, bus, idle, gen,
                    slot,
                );
            })?;
        self.emit_state();
        Ok(())
    }

    /// Send typed bytes to the program and reset the idle timer.
    pub fn input(&self, bytes: &[u8]) {
        let g = self.inner.lock().unwrap();
        if let Some(s) = g.as_ref() {
            *s.last_input.lock().unwrap() = Instant::now();
            *s.offset.lock().unwrap() = 0;
            let mut f = &s.master;
            let _ = f.write_all(&bytes[..bytes.len().min(4096)]);
        }
    }

    /// Resize the PTY and the screen model of the open session.
    pub fn resize(&self, cols: u16, rows: u16) {
        let g = self.inner.lock().unwrap();
        if let Some(s) = g.as_ref() {
            let (cols, rows) = (
                cols.clamp(MIN_COLS, MAX_COLS),
                rows.clamp(MIN_ROWS, MAX_ROWS),
            );
            s.screen.lock().unwrap().resize(cols, rows);
            set_winsize(&s.master, cols, rows);
        }
        drop(g);
        self.emit_state();
    }

    /// Scroll back (+) or forward (-) by `lines`.
    pub fn scroll(&self, lines: i32) {
        {
            let g = self.inner.lock().unwrap();
            let Some(s) = g.as_ref() else { return };
            let max = s.screen.lock().unwrap().scrollback_len();
            let mut off = s.offset.lock().unwrap();
            *off = (*off as i64 + lines as i64).clamp(0, max as i64) as usize;
        }
        self.emit_state();
    }

    /// End the session and hang up its process group.
    pub fn close(&self) {
        let session = self.inner.lock().unwrap().take();
        if let Some(s) = session {
            kill_session(s.pid, &s.alive);
        }
        self.emit_closed("closed");
    }
}

/// Command listener: Term* commands. The lock check happens here.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // Locking the HomePod closes an open shell, so its screen cannot stay visible behind the lock.
    let mut ev = st.bus.subscribe();
    let st_lock = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::LockState { locked: true, .. }) if !allowed(&st_lock) => {
                    st_lock.tools.term.close();
                    st_lock.tools.term.emit_closed("locked");
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::TermOpen { cols, rows }) => {
                    if !allowed(&st) {
                        st.tools.term.emit_closed("locked");
                        continue;
                    }
                    let st2 = st.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Err(e) = st2.tools.term.open(cols, rows) {
                            tracing::info!("terminal: {e}");
                        }
                    })
                    .await;
                }
                // SSH from the saved server list: needs both the Terminal and the SSH area of the lock.
                Ok(Command::SshConnect { id, cols, rows }) => {
                    if !allowed(&st)
                        || !crate::services::lock::allowed(crate::services::lock::Area::Tunnels)
                    {
                        st.tools.term.emit_closed("locked");
                        continue;
                    }
                    let st2 = st.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        match st2.tools.tunnels.session_argv(id) {
                            Ok(argv) => {
                                if let Err(e) = st2.tools.term.open_ssh(&argv, cols, rows) {
                                    tracing::info!("ssh: {e}");
                                }
                            }
                            Err(e) => st2.tools.term.emit_closed(&format!("ssh: {e}")),
                        }
                    })
                    .await;
                }
                Ok(Command::TermInput(bytes)) if allowed(&st) => st.tools.term.input(&bytes),
                Ok(Command::TermResize { cols, rows }) => st.tools.term.resize(cols, rows),
                Ok(Command::TermScroll(n)) => st.tools.term.scroll(n),
                Ok(Command::TermClose) => st.tools.term.close(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
