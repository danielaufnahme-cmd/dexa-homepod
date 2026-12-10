//! `dexa-companion notify -- <command...>`: run a command, then report its
//! result to the HomePod. The command's exit status is passed through.

use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use dexa_link::ToHomepod;

use crate::config::Config;
use crate::transport;

/// Exit code of a finished process (128 + signal when killed by one).
pub fn exit_code_of(status: &ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
        .unwrap_or(1)
}

/// Display form of the command line (for the HomePod's screen only).
pub fn command_line(args: &[String]) -> String {
    crate::proc::short(&args.join(" "), 200)
}

/// `notify-send` call for a short desktop notification (argv, no shell).
pub fn notify_send_argv(title: &str, body: &str) -> Vec<String> {
    ["notify-send", "-a", "Dexa companion", "--", title, body]
        .map(String::from)
        .to_vec()
}

/// `xdg-open <url>`. The caller has checked `dexa_link::valid_open_url`, so the URL starts with
/// `http://` or `https://` and can never be read as an option.
pub fn open_url_argv(url: &str) -> Vec<String> {
    vec!["xdg-open".into(), url.into()]
}

/// Send a `JobDone` over whichever link works, with a short overall timeout.
pub async fn report(cfg: &Config, msg: ToHomepod) -> Result<(), String> {
    if cfg.token.is_empty() {
        return Err("no pairing token in the config".into());
    }
    let http = transport::short_client();
    let send = async {
        let link = transport::choose_link(&http, &cfg.usb_url, &cfg.lan_url, cfg.token.expose())
            .await
            .map_err(|e| e.to_string())?;
        transport::post_event(&http, &link.base, cfg.token.expose(), &msg).await
    };
    tokio::time::timeout(Duration::from_secs(6), send)
        .await
        .map_err(|_| "timeout".to_string())?
}

/// Entry point of the subcommand; returns the process exit code.
pub fn run(args: &[String], cfg: &Config) -> i32 {
    let Some((prog, rest)) = args.split_first() else {
        eprintln!("usage: dexa-companion notify -- <command> [args...]");
        return 2;
    };
    let start = Instant::now();
    let status = match std::process::Command::new(prog).args(rest).status() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("dexa-companion: cannot run {prog}: {e}");
            return 127;
        }
    };
    let code = exit_code_of(&status);
    let msg = ToHomepod::JobDone {
        command: command_line(args),
        exit_code: code,
        duration_ms: start.elapsed().as_millis() as u64,
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let sent = match rt {
        Ok(rt) => rt.block_on(report(cfg, msg)),
        Err(e) => Err(e.to_string()),
    };
    if let Err(e) = sent {
        eprintln!("dexa-companion: warning: HomePod not notified ({e})");
    }
    code
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_argvs() {
        assert_eq!(
            open_url_argv("https://a.b/c"),
            ["xdg-open", "https://a.b/c"]
        );
        let n = notify_send_argv("T", "-x body");
        assert_eq!(n[n.len() - 2..], ["T", "-x body"]);
        assert!(n.contains(&"--".to_string()));
    }

    use super::*;

    #[test]
    fn exit_codes_pass_through() {
        let cfg = Config::default(); // no token: nothing is sent, nothing is read from disk
        assert_eq!(run(&["true".into()], &cfg), 0);
        assert_eq!(run(&["sh".into(), "-c".into(), "exit 7".into()], &cfg), 7);
        assert_eq!(run(&["definitely-not-a-program-xyz".into()], &cfg), 127);
        assert_eq!(run(&[], &cfg), 2);
    }

    #[test]
    fn signal_exit_is_128_plus() {
        let st = std::process::Command::new("sh")
            .args(["-c", "kill -TERM $$"])
            .status()
            .unwrap();
        assert_eq!(exit_code_of(&st), 128 + 15);
    }

    #[test]
    fn command_line_is_joined_and_short() {
        assert_eq!(command_line(&["make".into(), "-j8".into()]), "make -j8");
        assert!(command_line(&["x".repeat(500)]).chars().count() <= 201);
    }

    #[tokio::test]
    async fn report_reaches_a_mock_homepod_and_unreachable_is_an_error() {
        let (base, seen) = transport::testutil::homepod("tok").await;
        let dead = transport::testutil::dead_url().await;
        let cfg = Config {
            token: crate::config::Secret::new("tok"),
            usb_url: dead.clone(),
            lan_url: base,
            ..Config::default()
        };
        let msg = ToHomepod::JobDone {
            command: "make".into(),
            exit_code: 0,
            duration_ms: 5,
        };
        report(&cfg, msg.clone()).await.unwrap();
        let body = seen.lock().unwrap().last().unwrap().1.clone();
        assert!(body.contains(r#""type":"job_done""#) && body.contains(r#""command":"make""#));
        let down = Config {
            token: crate::config::Secret::new("tok"),
            usb_url: dead.clone(),
            lan_url: dead,
            ..Config::default()
        };
        assert!(report(&down, msg).await.is_err());
    }
}
