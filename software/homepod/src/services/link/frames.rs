//! Handling of the frames the PC posts to the HomePod (`ToHomepod`), plus drop and screenshot storage.

use super::hub::{now_text, DropEntry, LinkHub, Telemetry};
use super::text::{fmt_duration, result_text};
use super::{KEEP_ENTRIES, KEEP_SCREENSHOTS};
use crate::bus::{Command, Event};
use dexa_link::{cap_clipboard, decode_png, DropKind, ToHomepod, MAX_TEXT_BYTES};
use std::path::PathBuf;

impl LinkHub {
    pub fn handle_frame(&self, msg: ToHomepod) {
        match msg {
            ToHomepod::Hello { version } => {
                tracing::info!("link: PC companion {version} says hello");
                self.inner.lock().unwrap().pc_version = Some(version);
                self.toast("PC connected".into());
            }
            ToHomepod::Telemetry {
                cpu_temp_c,
                gpu_temp_c,
                ram_used_mb,
                ram_total_mb,
                vram_used_mb,
                vram_total_mb,
                ..
            } => {
                self.inner.lock().unwrap().telemetry = Some(Telemetry {
                    cpu_temp_c,
                    gpu_temp_c,
                    ram_used_mb,
                    ram_total_mb,
                    vram_used_mb,
                    vram_total_mb,
                });
                self.bus.emit(Event::PcTelemetry {
                    cpu_temp_c,
                    gpu_temp_c,
                    ram_used_mb,
                    ram_total_mb,
                    vram_used_mb,
                    vram_total_mb,
                    online: true,
                });
            }
            ToHomepod::JobDone {
                command,
                exit_code,
                duration_ms,
            } => {
                let name: String = command.chars().take(60).collect();
                let text = format!(
                    "{name} {} after {}",
                    if exit_code == 0 {
                        "finished".to_owned()
                    } else {
                        format!("failed (exit {exit_code})")
                    },
                    fmt_duration(duration_ms)
                );
                self.bus.emit(Event::PcJobDone {
                    command,
                    exit_code,
                    duration_ms,
                });
                self.notify("PC job done", &text);
                self.toast(format!("PC: {text}"));
            }
            ToHomepod::Chat { text } => {
                let text: String = text.chars().take(MAX_TEXT_BYTES).collect();
                self.bus.emit(Event::PcChat { text: text.clone() });
                self.notify("From your PC", &text);
                self.toast(format!("PC: {}", text.chars().take(80).collect::<String>()));
            }
            ToHomepod::Drop { kind, content } => {
                let kind = match kind {
                    DropKind::Link => "link",
                    DropKind::Text => "text",
                    DropKind::File => "file",
                };
                let content: String = content.chars().take(MAX_TEXT_BYTES).collect();
                self.store_drop(DropEntry {
                    time: now_text(),
                    kind: kind.into(),
                    content: content.clone(),
                });
                self.bus.emit(Event::PcDrop {
                    kind: kind.into(),
                    content: content.clone(),
                });
                self.notify(&format!("Drop box ({kind})"), &content);
            }
            ToHomepod::Clipboard { entries } => {
                let list: Vec<String> =
                    cap_clipboard(entries).into_iter().map(|e| e.text).collect();
                self.inner.lock().unwrap().clipboard = list;
            }
            ToHomepod::MacroResult { id, ok, message } => {
                self.toast(format!("PC macro {id}: {}", result_text(ok, &message)));
            }
            ToHomepod::RestartResult { ok, message } => {
                self.toast(format!("PC restart: {}", result_text(ok, &message)));
            }
            ToHomepod::ControlResult { what, ok, message } => {
                self.toast(format!("PC {what}: {}", result_text(ok, &message)));
            }
            ToHomepod::ScreenshotReply {
                request_id,
                ok,
                png_base64,
                error,
            } => {
                let pending = self
                    .inner
                    .lock()
                    .unwrap()
                    .pending_screens
                    .remove(&request_id);
                if !pending {
                    tracing::warn!(
                        "link: screenshot reply {request_id} was not asked for; dropped"
                    );
                    return;
                }
                if !ok {
                    self.toast(format!(
                        "PC screenshot failed: {}",
                        error
                            .unwrap_or_default()
                            .chars()
                            .take(80)
                            .collect::<String>()
                    ));
                    return;
                }
                match png_base64.as_deref().map(decode_png) {
                    Some(Ok(png)) if png.starts_with(b"\x89PNG\r\n\x1a\n") => {
                        match self.save_screenshot(request_id, &png) {
                            Ok(path) => {
                                self.inner.lock().unwrap().last_screenshot = Some(path.clone());
                                self.bus.emit(Event::PcScreenshot { path });
                                self.toast("PC screenshot saved".into());
                            }
                            Err(e) => tracing::warn!("link: could not save screenshot: {e}"),
                        }
                    }
                    _ => self.toast("PC screenshot was not a valid picture".into()),
                }
            }
            ToHomepod::MicInUse { active } => {
                let changed =
                    std::mem::replace(&mut self.inner.lock().unwrap().mic_in_use, active) != active;
                if changed {
                    self.bus.send(Command::PcMicInUse { active });
                }
            }
            ToHomepod::GitSyncResult { repos, .. } => {
                let behind = repos.iter().filter(|r| r.behind > 0).count();
                let dirty = repos.iter().filter(|r| r.dirty > 0).count();
                let failed = repos.iter().filter(|r| r.error.is_some()).count();
                self.toast(format!(
                    "Git sync: {} repos, {behind} behind, {dirty} dirty, {failed} errors",
                    repos.len()
                ));
            }
        }
    }

    fn store_drop(&self, entry: DropEntry) {
        let mut g = self.inner.lock().unwrap();
        g.drops.insert(0, entry);
        g.drops.truncate(KEEP_ENTRIES);
        let dir = self.data_dir.join("state");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(text) = serde_json::to_string_pretty(&g.drops) {
            let _ = std::fs::write(dir.join("drops.json"), text);
        }
    }

    fn save_screenshot(&self, request_id: u64, png: &[u8]) -> std::io::Result<String> {
        let dir = self.data_dir.join("pc_screens");
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!(
            "pc-{}-{request_id}.png",
            chrono::Utc::now().timestamp()
        ));
        std::fs::write(&file, png)?;
        // Keep the newest few; the names sort by time.
        let mut all: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|x| x == "png")
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("pc-"))
            })
            .collect();
        all.sort();
        let extra = all.len().saturating_sub(KEEP_SCREENSHOTS);
        for old in &all[..extra] {
            let _ = std::fs::remove_file(old);
        }
        Ok(file.to_string_lossy().into_owned())
    }
}
