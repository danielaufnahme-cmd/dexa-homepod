//! USB movie import screen and the "USB drive found" notice (services/usbimport.rs does the copying).

use super::*;

impl ToolsUi {
    pub(super) fn show_usb_notice(
        &mut self,
        w: &MainWindow,
        device: &str,
        label: &str,
        count: u32,
    ) {
        self.notice_device = device.to_string();
        let videos = if count == 1 {
            "1 video".to_string()
        } else {
            format!("{count} videos")
        };
        w.global::<Tools>()
            .set_usb_notice(ss(format!("{label} · {videos}")));
    }

    pub fn hide_usb_notice(&mut self, w: &MainWindow) {
        self.notice_device.clear();
        w.global::<Tools>().set_usb_notice("".into());
    }

    /// The import screen opens (or is refreshed): read the drives again.
    pub fn open_import(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_imp_scanning(true);
        if !self.imp_running {
            t.set_imp_result("".into());
        }
        self.fill_import(w);
        Out::cmd(Command::UsbImportScan)
    }

    pub(super) fn apply_import_list(&mut self, w: &MainWindow, list: UsbImportList) {
        // Ticks survive a refresh for the files that are still there.
        self.imp_sel
            .retain(|id| list.entries.iter().any(|e| &e.id == id));
        self.imp = list;
        w.global::<Tools>().set_imp_scanning(self.imp.scanning);
        self.fill_import(w);
    }

    pub(super) fn apply_import_progress(&mut self, w: &MainWindow, p: &UsbImportProgress) {
        let t = w.global::<Tools>();
        self.imp_running = p.running;
        t.set_imp_running(p.running);
        t.set_imp_file(ss(&p.file));
        t.set_imp_step(ss(if p.count > 0 {
            format!("File {} of {}", p.index.max(1), p.count)
        } else {
            String::new()
        }));
        t.set_imp_file_frac(p.file_frac.clamp(0.0, 1.0));
        t.set_imp_total_frac(p.total_frac.clamp(0.0, 1.0));
        t.set_imp_total_text(ss(format!(
            "{} of {}",
            fmt_bytes(p.done_bytes),
            fmt_bytes(p.total_bytes)
        )));
        if !p.running && !p.message.is_empty() {
            t.set_imp_result(ss(&p.message));
            t.set_imp_result_ok(p.ok);
            if p.ok {
                self.imp_sel.clear();
            }
        }
        self.fill_import(w);
    }

    /// Rows, the selection line and the space check of the import screen.
    pub(super) fn fill_import(&mut self, w: &MainWindow) {
        let t = w.global::<Tools>();
        let rows: Vec<ImportRowUi> = self
            .imp
            .entries
            .iter()
            .map(|e| {
                let mut sub = vec![fmt_bytes(e.size_bytes), e.target.clone()];
                if !e.folder.is_empty() {
                    sub.push(format!("{} / {}", e.drive, e.folder));
                } else {
                    sub.push(e.drive.clone());
                }
                ImportRowUi {
                    id: ss(&e.id),
                    name: ss(&e.name),
                    sub: ss(sub.join("  ·  ")),
                    checked: self.imp_sel.contains(&e.id),
                }
            })
            .collect();
        let n = self.imp_sel.len();
        t.set_imp_all(n > 0 && n == rows.len());
        t.set_imp_rows(model(rows));
        t.set_imp_count(n as i32);
        let (m, s) = crate::services::usbimport::selection_bytes(&self.imp, &self.imp_sel);
        t.set_imp_sel_text(ss(format!("{n} selected · {}", fmt_bytes(m + s))));
        let free = if self.imp.same_disk {
            self.imp.free_movies
        } else {
            self.imp.free_movies.min(self.imp.free_series)
        };
        t.set_imp_free_text(ss(if self.imp.entries.is_empty() && free == 0 {
            String::new()
        } else {
            format!("{} free", fmt_bytes(free))
        }));
        let fits = crate::services::usbimport::check_space(
            m,
            s,
            self.imp.free_movies,
            self.imp.free_series,
            self.imp.same_disk,
        );
        t.set_imp_fits(fits.is_ok());
        t.set_imp_warn(ss(fits.err().unwrap_or_default()));
    }

    pub fn imp_toggle(&mut self, w: &MainWindow, id: &str) -> Out {
        if self.imp_running || !self.imp.entries.iter().any(|e| e.id == id) {
            return Out::default();
        }
        if !self.imp_sel.remove(id) {
            self.imp_sel.insert(id.to_string());
        }
        w.global::<Tools>().set_imp_result("".into());
        self.fill_import(w);
        Out::default()
    }

    pub fn imp_all_set(&mut self, w: &MainWindow, on: bool) -> Out {
        if self.imp_running {
            return Out::default();
        }
        self.imp_sel = if on {
            self.imp.entries.iter().map(|e| e.id.clone()).collect()
        } else {
            Default::default()
        };
        w.global::<Tools>().set_imp_result("".into());
        self.fill_import(w);
        Out::default()
    }

    /// Start copying the ticked files; a selection that does not fit is refused here already.
    pub fn imp_start(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        if self.imp_running || self.imp_sel.is_empty() {
            return Out::default();
        }
        if !t.get_imp_fits() {
            return Out::toast(t.get_imp_warn().to_string());
        }
        t.set_imp_result("".into());
        Out::cmd(Command::UsbImportStart {
            ids: self.imp_sel.iter().cloned().collect(),
        })
    }
}
