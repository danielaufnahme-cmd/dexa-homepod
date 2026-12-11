//! Maps bus events of the Tools, media and lock families onto the Tools screens.

use super::*;

impl ToolsUi {
    /// Apply one bus event of the Tools / media / lock families. Anything else is ignored.
    pub fn apply(&mut self, w: &MainWindow, ev: Event) -> Out {
        let t = w.global::<Tools>();
        match ev {
            Event::TermOutput(s) => self.apply_term(w, &s),
            Event::Tunnels(list) => self.apply_tunnels(w, list),
            Event::SshQuick(r) => self.apply_quick(w, r),
            Event::SshDocker { id, ok } => self.apply_docker(w, id, ok),
            Event::CinemaLibrary(lib) => {
                self.cinema = lib;
                self.fill_cinema(w);
            }
            Event::CinemaPlayback(p) => self.apply_playback(w, &p),
            Event::DisplayHandover { to_player } => self.apply_handover(w, to_player),
            Event::UsbDrives(drives) => {
                // The notice goes when its drive does.
                if !self.notice_device.is_empty()
                    && !drives.iter().any(|d| d.device == self.notice_device)
                {
                    self.notice_device.clear();
                    t.set_usb_notice("".into());
                }
                t.set_usb_drives(model(
                    drives
                        .iter()
                        .map(|d| UsbRowUi {
                            device: ss(&d.device),
                            label: ss(if d.label.is_empty() {
                                "USB drive"
                            } else {
                                d.label.as_str()
                            }),
                            detail: ss(format!("{}  ·  {}", d.device, d.size)),
                            mount: ss(&d.mountpoint),
                        })
                        .collect(),
                ));
            }
            Event::UsbEjectResult {
                device: _,
                ok,
                message,
            } => {
                t.set_usb_result(ss(&message));
                t.set_usb_result_ok(ok);
                return Out::toast(message);
            }
            Event::UsbVideosFound {
                device,
                label,
                count,
            } => self.show_usb_notice(w, &device, &label, count),
            Event::UsbImportList(list) => self.apply_import_list(w, list),
            Event::UsbImportProgress(p) => self.apply_import_progress(w, &p),
            Event::SelfTest(v) => apply_selftest(&t, &v),
            Event::HealthReport(v) => apply_health(&t, &v),
            Event::HotspotState(h) => self.apply_hotspot(w, &h),
            Event::Mixer(m) => self.apply_mixer(w, &m),
            Event::LibraryState(info) => self.apply_library(w, &info),
            Event::SummaryLanguage { default } => t.set_summary_lang(ss(&default)),
            Event::OfflineAi(info) => {
                t.set_ai_mode(ss(&info.mode));
                t.set_ai_size(ss(if info.size_text.is_empty() && info.size_bytes > 0 {
                    fmt_bytes(info.size_bytes)
                } else {
                    info.size_text.clone()
                }));
                t.set_ai_downloaded(info.downloaded);
                t.set_ai_downloading(info.downloading);
                t.set_ai_progress(info.progress.clamp(0.0, 1.0));
                t.set_ai_error(ss(&info.error));
                t.set_ai_loaded(info.loaded);
                t.set_ai_ram(ss(if info.loaded && info.ram_mb > 0 {
                    format!("{} MB RAM", info.ram_mb)
                } else {
                    String::new()
                }));
                t.set_ai_llama(info.llama_server_found);
            }
            Event::OfflineAnswer { text, model: _ } => {
                self.offline_text = text.clone();
                t.set_answer_offline(true);
                w.set_voice_answer_text(ss(&text));
            }
            Event::LockState {
                locked,
                areas,
                lockout_until,
                guest,
            } => return self.apply_lock_state(w, locked, areas, lockout_until, guest),
            Event::Alarms(list) => {
                self.alarms = list;
                self.fill_alarms(w);
            }
            _ => {}
        }
        Out::default()
    }

    /// `Event::Answer`: a normal answer drops the "offline" tag unless it is the offline text itself.
    pub fn answer_seen(&mut self, w: &MainWindow, text: &str) {
        if text != self.offline_text {
            w.global::<Tools>().set_answer_offline(false);
        }
    }

    pub(super) fn apply_library(
        &mut self,
        w: &MainWindow,
        i: &crate::services::musicsync::LibraryInfo,
    ) {
        let t = w.global::<Tools>();
        let known = i.server != "off";
        t.set_lib_known(known);
        let budget = if i.budget_bytes > 0 {
            format!("{} of {}", fmt_bytes(i.bytes), fmt_bytes(i.budget_bytes))
        } else {
            format!("{} (no limit)", fmt_bytes(i.bytes))
        };
        let kept = if i.pinned > 0 {
            format!("  ·  {} kept", i.pinned)
        } else {
            String::new()
        };
        t.set_lib_line(ss(format!("{} tracks  ·  {budget}{kept}", i.tracks)));
        t.set_lib_frac(if i.budget_bytes > 0 {
            (i.bytes as f64 / i.budget_bytes as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        });
        let mut q = Vec::new();
        if i.queued > 0 {
            q.push(format!("{} queued", i.queued));
        }
        if !i.downloading.is_empty() {
            q.push(format!("Downloading {}", i.downloading));
        }
        if i.failed > 0 {
            q.push(format!("{} failed", i.failed));
        }
        t.set_lib_queue(ss(q.join("  ·  ")));
        t.set_lib_failed(i.failed as i32);
        t.set_lib_progress(i.progress.clamp(0.0, 1.0));
        let server = match i.server.as_str() {
            "idle" => format!(
                "Up to date{}",
                if i.last_sync.is_empty() {
                    String::new()
                } else {
                    format!("  ·  last sync {}", i.last_sync)
                }
            ),
            "syncing" => "Syncing...".to_string(),
            "not implemented" => "This music server type is not supported yet".to_string(),
            "off" => String::new(),
            other => other.to_string(),
        };
        t.set_lib_server(ss(server));
    }
}
