//! Hand-over of the screen to Desktop Mode for movies (the device UI steps aside while mpv plays).
//! The state machine of the device hand-over, apart from mpv itself. Everything here is pure or goes through
//! [`handover::Backend`], so tests run it with a fake. The other half (mpv under a time limit, result file, return of the
//! UI) is the shell part of `deploy/desktop/homepod-desktop` and has its own test.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{is_video, safe_arg};

/// Where the root helper reads the request: fixed, because it cannot know a custom data dir.
pub const DEVICE_DATA_DIR: &str = "/var/lib/homepod";
pub const REQUEST_REL: &str = "state/cinema-request";
/// Written by the root helper into a root-owned folder (the homepod-owned state dir would allow symlink tricks).
pub const RESULT_PATH: &str = "/run/homepod-movie/result";
/// How long the app waits for the helper to stop it; still alive after this = the hand-over did not happen.
pub const HANDOVER_WAIT: Duration = Duration::from_secs(30);

/// What `play` does with a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Strategy {
    /// mpv runs next to this app (dev PC, a Wayland/X session, or the user's own `pre_play` hand-over).
    Direct,
    /// Hand the display to the Desktop Mode helper (device, speaker UI on screen).
    DesktopSession,
    /// Do nothing; the text is the toast.
    Refused(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct StrategyInput {
    pub device_build: bool,
    pub has_display_session: bool,
    pub custom_hooks: bool,
    pub helper_installed: bool,
    pub device_data_dir: bool,
    pub desktop_lock_open: bool,
}

pub fn choose(i: StrategyInput) -> Strategy {
    if !i.device_build || i.has_display_session || i.custom_hooks {
        Strategy::Direct
    } else if !i.helper_installed || !i.device_data_dir {
        Strategy::Refused("Movies need Desktop Mode, which is not set up on this device")
    } else if !i.desktop_lock_open {
        Strategy::Refused("The privacy lock is closed. Unlock Dexa first.")
    } else {
        Strategy::DesktopSession
    }
}

/// One movie for the helper. Rendered as `key=value` lines (no JSON: the helper is a shell script).
#[derive(Debug, Clone, PartialEq)]
pub struct MovieRequest {
    pub token: String,
    pub issued: u64,
    pub file: String,
    pub start_s: f64,
    pub max_seconds: u64,
    pub audio_device: String,
    pub alang: String,
    pub slang: String,
}

impl MovieRequest {
    /// The file text; refuses anything the helper would refuse (it re-checks every value).
    pub fn render(&self) -> Result<String, String> {
        let clean = |s: &str| !s.contains(['\n', '\r', '\0']);
        if !self.file.starts_with('/') || !clean(&self.file) || !is_video(&self.file) {
            return Err("That file cannot be handed over".into());
        }
        if self.token.is_empty()
            || !self.token.chars().all(|c| c.is_ascii_alphanumeric())
            || self.token.len() > 40
        {
            return Err("Bad hand-over token".into());
        }
        for v in [&self.audio_device, &self.alang, &self.slang] {
            if !v.is_empty() && !safe_arg(v) {
                return Err("A player setting has characters the hand-over does not allow".into());
            }
        }
        if !(30..=86_400).contains(&self.max_seconds) {
            return Err("Bad time limit".into());
        }
        Ok(format!(
            "token={}\nissued={}\nfile={}\nstart={:.1}\nmax_seconds={}\naudio_device={}\nalang={}\nslang={}\n",
            self.token, self.issued, self.file, self.start_s.clamp(0.0, 999_999.0), self.max_seconds, self.audio_device, self.alang, self.slang
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultStatus {
    Ok,
    Crashed,
    Timeout,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MovieResult {
    pub token: String,
    pub status: ResultStatus,
    pub exit: i32,
    pub elapsed_s: u64,
}

pub fn parse_result(text: &str) -> Option<MovieResult> {
    let (mut token, mut status, mut exit, mut elapsed) = (None, None, 0, 0);
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k {
            "token" => token = Some(v.trim().to_owned()),
            "status" => {
                status = match v.trim() {
                    "ok" => Some(ResultStatus::Ok),
                    "crashed" => Some(ResultStatus::Crashed),
                    "timeout" => Some(ResultStatus::Timeout),
                    "failed" => Some(ResultStatus::Failed),
                    _ => None,
                }
            }
            "exit" => exit = v.trim().parse().unwrap_or(0),
            "elapsed" => elapsed = v.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    Some(MovieResult {
        token: token.filter(|t| !t.is_empty())?,
        status: status?,
        exit,
        elapsed_s: elapsed,
    })
}

/// What the app does after the restart with the helper's result: where to resume (if the movie was watched at all)
/// and what to tell the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub position_s: Option<f64>,
    pub toast: Option<String>,
}

pub fn outcome(start_s: f64, r: &MovieResult) -> Outcome {
    match r.status {
        ResultStatus::Ok => Outcome {
            position_s: Some(start_s + r.elapsed_s as f64),
            toast: None,
        },
        ResultStatus::Timeout => Outcome {
            position_s: Some(start_s + r.elapsed_s as f64),
            toast: Some("The movie hit the time limit and the screen came back".into()),
        },
        ResultStatus::Crashed => Outcome {
            position_s: (r.elapsed_s >= 30).then_some(start_s + r.elapsed_s as f64),
            toast: Some(format!(
                "The movie player stopped unexpectedly (code {})",
                r.exit
            )),
        },
        ResultStatus::Failed => Outcome {
            position_s: None,
            toast: Some("Desktop Mode did not start, so the movie did not play".into()),
        },
    }
}

/// The side effects of a hand-over request. The real one touches the file system and `sudo`; tests use a fake.
pub trait Backend: Send + Sync {
    fn write_request(&self, text: &str) -> io::Result<()>;
    fn remove_request(&self);
    /// Start the helper detached (it stops this very service).
    fn launch_helper(&self) -> io::Result<()>;
    /// Has the helper taken over (this process is about to be stopped)? Never true in the real thing: the helper
    /// kills the caller. A fake can flip it to test the success path.
    fn helper_took_over(&self) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handoff {
    TookOver,
    /// Nothing changed on screen: the request is removed and the speaker UI still owns the display.
    NotTaken(String),
}

/// request -> helper launched -> wait for the takeover. Any failure removes the request again, so the speaker UI
/// keeps the display and nothing stale can start a movie later.
pub async fn hand_over(
    b: &dyn Backend,
    req: &MovieRequest,
    wait: Duration,
    poll: Duration,
) -> Handoff {
    let text = match req.render() {
        Ok(t) => t,
        Err(e) => return Handoff::NotTaken(e),
    };
    if let Err(e) = b.write_request(&text) {
        b.remove_request();
        return Handoff::NotTaken(format!("Could not write the movie request: {e}"));
    }
    if let Err(e) = b.launch_helper() {
        b.remove_request();
        return Handoff::NotTaken(format!("Desktop Mode did not start: {e}"));
    }
    let deadline = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < deadline {
        if b.helper_took_over() {
            return Handoff::TookOver;
        }
        tokio::time::sleep(poll).await;
    }
    b.remove_request();
    Handoff::NotTaken(
        "Desktop Mode did not take over the screen (is the helper's sudo rule installed?)".into(),
    )
}

/// The real backend.
pub struct SystemBackend {
    pub request_path: PathBuf,
}

impl SystemBackend {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            request_path: data_dir.join(REQUEST_REL),
        }
    }
}

impl Backend for SystemBackend {
    fn write_request(&self, text: &str) -> io::Result<()> {
        if let Some(d) = self.request_path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = self.request_path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.request_path)
    }

    fn remove_request(&self) {
        let _ = std::fs::remove_file(&self.request_path);
        let _ = std::fs::remove_file(self.request_path.with_extension("tmp"));
    }

    fn launch_helper(&self) -> io::Result<()> {
        use std::process::{Command as Proc, Stdio};
        let argv = crate::services::desktop::start_argv();
        let mut c = Proc::new(argv[0]);
        c.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            c.process_group(0);
        }
        // UNVERIFIED on hardware: sudo -n really starts the helper from the service (NoNewPrivileges=false), the
        // helper stops homepod, MangoWC comes up on the DSI display and mpv draws there.
        c.spawn().map(|_| ())
    }

    fn helper_took_over(&self) -> bool {
        false
    }
}
