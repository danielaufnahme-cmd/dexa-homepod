//! Movies tool (Desktop Mode hand-over): library browser and playback controls.

use super::*;

pub(super) fn duration_text(secs: f64) -> String {
    if secs <= 0.0 {
        return String::new();
    }
    let m = (secs / 60.0).round() as u64;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

pub(super) fn item_sub(i: &crate::services::tooltypes::CinemaItem) -> String {
    let mut parts = Vec::new();
    let d = duration_text(i.duration_s);
    if !d.is_empty() {
        parts.push(d);
    }
    if i.watched {
        parts.push("Watched".to_string());
    } else if i.duration_s > 0.0 && i.position_s > 5.0 {
        parts.push(format!(
            "{} % in",
            (i.position_s / i.duration_s * 100.0).round() as u32
        ));
    }
    parts.join("  ·  ")
}

pub(super) fn item_progress(i: &crate::services::tooltypes::CinemaItem) -> f32 {
    if i.duration_s > 0.0 {
        (i.position_s / i.duration_s).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

impl ToolsUi {
    pub(super) fn fill_cinema(&mut self, w: &MainWindow) {
        let t = w.global::<Tools>();
        let lib = &self.cinema;
        t.set_cin_available(lib.available);
        let tab = t.get_cin_tab();
        let home = std::env::var("HOME").unwrap_or_default();
        t.set_cin_dir(ss(short_dir(
            if tab == 0 {
                &lib.movies_dir
            } else {
                &lib.series_dir
            },
            &home,
        )));
        let mut rows: Vec<CinemaRowUi> = Vec::new();
        let mut crumb = String::new();
        if tab == 0 {
            for m in &lib.movies {
                rows.push(CinemaRowUi {
                    id: ss(&m.id),
                    title: ss(&m.title),
                    sub: ss(item_sub(m)),
                    progress: item_progress(m),
                    watched: m.watched,
                    playable: true,
                    deletable: true,
                });
            }
        } else if let Some(show) = self
            .cin_show
            .as_ref()
            .and_then(|n| lib.shows.iter().find(|s| &s.name == n))
        {
            crumb = show.name.clone();
            if let Some(season) = self
                .cin_season
                .and_then(|n| show.seasons.iter().find(|s| s.number == n))
            {
                crumb = format!("{} > Season {}", show.name, season.number);
                for e in &season.episodes {
                    let title = if e.title.is_empty() {
                        format!("Episode {}", e.episode)
                    } else {
                        format!("E{}  {}", e.episode, e.title)
                    };
                    rows.push(CinemaRowUi {
                        id: ss(&e.id),
                        title: ss(title),
                        sub: ss(item_sub(e)),
                        progress: item_progress(e),
                        watched: e.watched,
                        playable: true,
                        deletable: true,
                    });
                }
            } else {
                for s in &show.seasons {
                    let watched = s.episodes.iter().filter(|e| e.watched).count();
                    rows.push(CinemaRowUi {
                        id: ss(s.number.to_string()),
                        title: ss(format!("Season {}", s.number)),
                        sub: ss(format!(
                            "{} episodes  ·  {} watched",
                            s.episodes.len(),
                            watched
                        )),
                        progress: 0.0,
                        watched: false,
                        playable: false,
                        deletable: false,
                    });
                }
            }
        } else {
            for s in &lib.shows {
                let eps: usize = s.seasons.iter().map(|x| x.episodes.len()).sum();
                rows.push(CinemaRowUi {
                    id: ss(&s.name),
                    title: ss(&s.name),
                    sub: ss(format!("{} seasons  ·  {} episodes", s.seasons.len(), eps)),
                    progress: 0.0,
                    watched: false,
                    playable: false,
                    deletable: true,
                });
            }
        }
        t.set_cin_crumb(ss(crumb));
        t.set_cin_rows(model(rows));
    }

    pub fn cin_tab_set(&mut self, w: &MainWindow, tab: i32) -> Out {
        w.global::<Tools>().set_cin_tab(tab.clamp(0, 1));
        self.cin_show = None;
        self.cin_season = None;
        self.fill_cinema(w);
        Out::default()
    }

    pub fn cin_tap(&mut self, w: &MainWindow, id: &str) -> Out {
        let tab = w.global::<Tools>().get_cin_tab();
        if tab == 1 && self.cin_show.is_none() {
            self.cin_show = Some(id.to_string());
            self.cin_season = None;
            self.fill_cinema(w);
            return Out::default();
        }
        if tab == 1 && self.cin_season.is_none() {
            self.cin_season = id.parse().ok();
            self.fill_cinema(w);
            return Out::default();
        }
        Out::cmd(Command::CinemaPlay { id: id.to_string() })
    }

    pub fn cin_up(&mut self, w: &MainWindow) -> Out {
        if self.cin_season.take().is_none() {
            self.cin_show = None;
        }
        self.fill_cinema(w);
        Out::default()
    }

    /// Delete asks first: a row of the list (a movie, an episode, or a series at the top of the Series tab) or the
    /// playing item (`Tools.pb-id`). Unknown ids open nothing.
    pub fn cin_delete(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        let lib = &self.cinema;
        let item_name = |i: &crate::services::tooltypes::CinemaItem| {
            if i.kind == "episode" && !i.show.is_empty() {
                format!("{} S{}E{}", i.show, i.season, i.episode)
            } else {
                i.title.clone()
            }
        };
        let series_top = t.get_cin_tab() == 1 && self.cin_show.is_none();
        let found = if series_top && lib.shows.iter().any(|s| s.name == id) {
            Some((format!("show:{id}"), id.to_string()))
        } else {
            lib.movies
                .iter()
                .chain(
                    lib.shows
                        .iter()
                        .flat_map(|s| s.seasons.iter())
                        .flat_map(|s| s.episodes.iter()),
                )
                .find(|i| i.id == id)
                .map(|i| (i.id.clone(), item_name(i)))
        };
        if let Some((del_id, name)) = found {
            t.set_cin_del_name(ss(name));
            t.set_cin_del_id(ss(del_id));
        }
        Out::default()
    }

    pub fn cin_delete_confirm(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let id = t.get_cin_del_id().to_string();
        t.set_cin_del_id("".into());
        if id.is_empty() {
            return Out::default();
        }
        Out::cmd(Command::CinemaDelete { id })
    }

    pub fn cin_ctl(&mut self, key: &str) -> Out {
        let (action, value) = match key.split_once(':') {
            Some((a, v)) => (a, v.parse::<f64>().unwrap_or(0.0)),
            None => (key, 0.0),
        };
        Out::cmd(Command::CinemaCtl {
            action: action.to_string(),
            value,
        })
    }

    pub fn cin_seek(&mut self, frac: f32) -> Out {
        if self.pb_dur <= 0.0 {
            return Out::default();
        }
        Out::cmd(Command::CinemaCtl {
            action: "seek_abs".into(),
            value: (frac.clamp(0.0, 1.0) as f64) * self.pb_dur,
        })
    }

    pub(super) fn apply_playback(&mut self, w: &MainWindow, p: &CinemaPlayback) {
        let t = w.global::<Tools>();
        let state = if p.state.is_empty() {
            "stopped"
        } else {
            p.state.as_str()
        };
        self.pb_state = state.to_string();
        self.pb_dur = p.duration_s;
        t.set_pb_state(ss(state));
        let title = p
            .item
            .as_ref()
            .map(|i| {
                if i.kind == "episode" && !i.show.is_empty() {
                    format!("{}  S{}E{}  {}", i.show, i.season, i.episode, i.title)
                } else {
                    i.title.clone()
                }
            })
            .unwrap_or_default();
        t.set_pb_title(ss(title));
        t.set_pb_id(ss(p.item.as_ref().map(|i| i.id.as_str()).unwrap_or("")));
        t.set_pb_pos_text(ss(crate::ui::format_duration(p.position_s)));
        t.set_pb_dur_text(ss(crate::ui::format_duration(p.duration_s)));
        t.set_pb_frac(if p.duration_s > 0.0 {
            (p.position_s / p.duration_s).clamp(0.0, 1.0) as f32
        } else {
            0.0
        });
        let sel = |tracks: &[crate::services::tooltypes::CinemaTrack], none: &str| {
            tracks
                .iter()
                .find(|x| x.selected)
                .map(|x| {
                    if x.lang.is_empty() {
                        x.title.clone()
                    } else {
                        x.lang.clone()
                    }
                })
                .unwrap_or_else(|| none.to_string())
        };
        t.set_pb_sub(ss(if p.subtitle_tracks.is_empty() {
            String::new()
        } else {
            sel(&p.subtitle_tracks, "off")
        }));
        t.set_pb_audio(ss(if p.audio_tracks.len() < 2 {
            String::new()
        } else {
            sel(&p.audio_tracks, "")
        }));
        t.set_pb_error(ss(&p.error));
    }

    /// The video player takes the whole screen: plain black, UI animations stopped; restored when it gives it back.
    pub(super) fn apply_handover(&mut self, w: &MainWindow, to_player: bool) {
        w.global::<Tools>().set_handover(to_player);
        if to_player {
            if self.prev_anim.is_none() {
                self.prev_anim = Some(w.get_animations_enabled());
            }
            w.set_animations_enabled(false);
        } else if let Some(prev) = self.prev_anim.take() {
            w.set_animations_enabled(prev);
        }
    }
}
