//! Handlers for messages from the HomePod: one allow-listed action per `ToPc` variant.

use std::time::Duration;

use dexa_link::{encode_png, ToHomepod, ToPc};

use super::commands::truncate_text;
use super::git::git_sync;
use super::shared::Shared;
use super::ui::UiEvent;
use crate::config::{self, Config};

/// Act on one message from the HomePod.
pub async fn handle_message(shared: &Shared, msg: ToPc) {
    let cfg = shared.cfg();
    match msg {
        ToPc::Ping => {}
        ToPc::Chat { text } => shared.emit(UiEvent::Chat {
            mine: false,
            text: truncate_text(&text),
        }),
        ToPc::Macro { id } => {
            let res = run_macro(&cfg, &id).await;
            shared.log(format!(
                "Macro {}: {}",
                crate::proc::short(&id, 40),
                summary(&res)
            ));
            let _ = shared
                .post(ToHomepod::MacroResult {
                    id,
                    ok: res.is_ok(),
                    message: text_of(res),
                })
                .await;
        }
        ToPc::Restart => {
            let res = run_macro(&cfg, "restart").await;
            shared.log(format!("Restart request: {}", summary(&res)));
            let _ = shared
                .post(ToHomepod::RestartResult {
                    ok: res.is_ok(),
                    message: text_of(res),
                })
                .await;
        }
        ToPc::Brightness { output, percent } => {
            let res = crate::monitor::set_brightness(&cfg, &output, percent).await;
            report_control(shared, "Brightness", "brightness", res).await;
        }
        ToPc::NightLight { on, temperature } => {
            let res = shared.night.set(on, temperature).await;
            report_control(shared, "Night light", "night_light", res).await;
        }
        ToPc::Screenshot { request_id } => {
            let result = if cfg.screenshot.enabled {
                match crate::screenshot::capture().await {
                    Ok(png) => encode_png(&png).map_err(|e| e.to_string()),
                    Err(e) => Err(e),
                }
            } else {
                Err("screenshots are disabled in the PC config".into())
            };
            shared.log(format!(
                "Screenshot: {}",
                if result.is_ok() {
                    "sent"
                } else {
                    "refused or failed"
                }
            ));
            let reply = match result {
                Ok(b64) => ToHomepod::ScreenshotReply {
                    request_id,
                    ok: true,
                    png_base64: Some(b64),
                    error: None,
                },
                Err(e) => ToHomepod::ScreenshotReply {
                    request_id,
                    ok: false,
                    png_base64: None,
                    error: Some(e),
                },
            };
            let _ = shared.post(reply).await;
        }
        ToPc::VoiceNote { markdown, created } => {
            let inbox = config::expand_tilde(&cfg.notes.inbox);
            match crate::notes::append_note(&inbox, &markdown, &created) {
                Ok(p) => shared.log(format!("Voice note saved to {}", p.display())),
                Err(e) => shared.log(format!("Voice note refused: {e}")),
            }
        }
        ToPc::GitSync { request_id } => git_sync(shared, request_id).await,
        ToPc::Wheel { delta } => shared.emit(UiEvent::Knob(format!("Knob {delta:+}"))),
        ToPc::SetClipboard { text } => {
            let res = if !cfg.clipboard.receive {
                Err("receiving clipboard text is disabled in the PC config".to_string())
            } else if text.is_empty() || text.len() > dexa_link::MAX_CLIPBOARD_ENTRY_BYTES {
                Err("text is empty or too long".to_string())
            } else {
                let o = crate::proc::run_with_stdin(
                    &["wl-copy".to_string()],
                    text.as_bytes(),
                    Duration::from_secs(5),
                )
                .await;
                match o {
                    Ok(o) if o.code == 0 => Ok("copied".to_string()),
                    Ok(o) => Err(crate::proc::short(&o.stderr, 100)),
                    Err(e) => Err(e),
                }
            };
            // The text itself is never logged.
            shared.log(format!("Clipboard from HomePod: {}", summary(&res)));
            if res.is_ok() {
                let _ = crate::proc::run(
                    &crate::notify::notify_send_argv(
                        "Clipboard",
                        "The HomePod copied text to your clipboard",
                    ),
                    Duration::from_secs(3),
                    &[],
                )
                .await;
            }
        }
        ToPc::OpenUrl { url } => {
            let res = if !cfg.open_url.enabled {
                Err("opening links is disabled in the PC config".to_string())
            } else if !dexa_link::valid_open_url(&url) {
                Err("only http and https links are opened".to_string())
            } else {
                let _ = crate::proc::run(
                    &crate::notify::notify_send_argv(
                        "Opening a link",
                        &crate::proc::short(&url, 120),
                    ),
                    Duration::from_secs(3),
                    &[],
                )
                .await;
                crate::proc::spawn_detached(&crate::notify::open_url_argv(&url))
                    .map(|()| "opened".to_string())
            };
            shared.log(format!("Open link: {}", summary(&res)));
        }
        ToPc::Volume { percent } => {
            shared.emit(UiEvent::Knob(format!("HomePod volume {percent}%")))
        }
    }
}

fn summary(r: &Result<String, String>) -> String {
    match r {
        Ok(s) if s.is_empty() => "ok".into(),
        Ok(s) => format!("ok ({})", crate::proc::short(s, 60)),
        Err(e) => format!("refused/failed ({})", crate::proc::short(e, 80)),
    }
}

fn text_of(r: Result<String, String>) -> String {
    crate::proc::short(&r.unwrap_or_else(|e| e), 300)
}

/// Resolve `id` against the configured macros and run it.
async fn run_macro(cfg: &Config, id: &str) -> Result<String, String> {
    match crate::macros::resolve(cfg, id) {
        Ok(plan) => crate::macros::execute(&plan).await,
        Err(e) => Err(e.to_string()),
    }
}

/// Log a control result (`label`) and answer the HomePod with `what` as its key.
async fn report_control(shared: &Shared, label: &str, what: &str, res: Result<String, String>) {
    shared.log(format!("{label}: {}", summary(&res)));
    let _ = shared
        .post(ToHomepod::ControlResult {
            what: what.into(),
            ok: res.is_ok(),
            message: text_of(res),
        })
        .await;
}
