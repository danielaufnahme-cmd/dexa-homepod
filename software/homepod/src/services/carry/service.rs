//! `CarryService`: the state machine around the carry flags.

use super::*;

pub struct CarryService {
    pub(super) bus: Bus,
    pub cfg: CarryConfig,
    pub(super) path: PathBuf,
    pub(super) capacity_wh: f32,
    pub(super) flags: Mutex<CarryFlags>,
    pub(super) live: Mutex<Live>,
}

impl CarryService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: &Path) -> Self {
        let cfg: CarryConfig = config.section("carry");
        let pcfg: crate::services::power::PowerConfig = config.section("power");
        let path = data_dir.join("state").join("carry.json");
        let flags: CarryFlags = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let svc = Self {
            bus,
            capacity_wh: pcfg.capacity_mah / 1000.0 * pcfg.cells as f32 * 3.6,
            cfg,
            path,
            flags: Mutex::new(flags),
            live: Mutex::new(Live::default()),
        };
        svc.publish();
        svc
    }

    pub fn flags(&self) -> CarryFlags {
        self.flags.lock().unwrap().clone()
    }

    pub fn mode(&self) -> CarryKind {
        self.flags.lock().unwrap().mode
    }

    pub fn hdmi_connected(&self) -> bool {
        self.live.lock().unwrap().hdmi
    }

    fn persist(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string(&*self.flags.lock().unwrap()) {
            let _ = std::fs::write(&self.path, json);
        }
    }

    /// Push the mode into the lock rules and the screen guard.
    fn publish(&self) {
        let f = self.flags.lock().unwrap();
        school::set_carry(f.mode, f.screen_off_audio);
        let pct = if f.mode == CarryKind::General && f.sun_boost {
            self.cfg.sun_boost_pct.clamp(90, 100)
        } else {
            self.cfg.wake_brightness_pct.clamp(5, 100)
        };
        let idle = match f.mode {
            CarryKind::School => self.cfg.wake_idle_secs.clamp(15, 20),
            _ => 25,
        };
        school::set_carry_guard(pct, idle);
        OFFLINE_FIRST.store(
            f.mode == CarryKind::General && f.offline_first,
            Ordering::Relaxed,
        );
    }

    pub fn view(&self) -> CarryView {
        let f = self.flags.lock().unwrap().clone();
        let l = self.live.lock().unwrap().clone();
        let on_battery = crate::services::guards::on_battery(&l.power);
        let minutes = if on_battery {
            runtime_minutes(l.power.percent, self.capacity_wh, l.power.watts)
        } else {
            0
        };
        let what = activity(l.cinema_playing, l.music_playing, school::screen_off());
        let temp = l.temp_c.unwrap_or(0.0);
        let warn = f.mode != CarryKind::Off
            && thermal_action(l.temp_c, self.cfg.thermal_warn_c, self.cfg.thermal_off_c)
                != Thermal::Ok;
        let note = if warn {
            format!(
                "Hot: {temp:.0} °C. Powers off at {:.0} °C.",
                self.cfg.thermal_off_c
            )
        } else if f.usb_cut {
            format!(
                "Phone charging stopped at {:.0} %.",
                self.cfg.usb_cut_percent
            )
        } else if f.pretrip_charge {
            "Charging to 100 % for the trip.".to_owned()
        } else {
            String::new()
        };
        CarryView {
            mode: f.mode.as_str().into(),
            on_battery,
            battery_pct: l.power.percent,
            draw_w: l.power.watts,
            runtime_min: minutes,
            runtime_label: runtime_label(minutes, what),
            temp_c: temp,
            thermal_warn: warn,
            pretrip_charge: f.pretrip_charge,
            charge_limit_pct: if f.pretrip_charge {
                100
            } else {
                self.cfg.charge_limit_pct.clamp(50, 100)
            },
            usb_on: f.usb_on && !f.usb_cut,
            usb_watts: l.usb_watts,
            usb_cut: f.usb_cut,
            sun_boost: f.sun_boost,
            offline_first: f.offline_first,
            screen_off_audio: f.screen_off_audio,
            tethered: l.tethered,
            hotel_router: f.hotel_router,
            captive_url: l.captive_url,
            privacy_lock: f.privacy_lock,
            hdmi_connected: l.hdmi,
            monitor_choice: f.monitor_choice,
            keep_wifi: f.keep_wifi,
            note,
        }
    }

    pub fn emit(&self) {
        self.bus.emit(Event::Carry(self.view()));
    }

    /// Switch the mode. Returns what else must happen.
    pub fn set_mode(&self, mode: CarryKind, now_unix: i64) -> Vec<Effect> {
        let mut out = Vec::new();
        let old = {
            let mut f = self.flags.lock().unwrap();
            let old = f.mode;
            if old == mode {
                return out;
            }
            f.mode = mode;
            f.since_unix = if mode == CarryKind::Off { 0 } else { now_unix };
            f.away = AwayTracker::default();
            f.screen_off_audio = false;
            f.sun_boost = false;
            f.offline_first = false;
            f.offline_auto = false;
            f.monitor_choice.clear();
            if mode == CarryKind::School {
                f.keep_wifi = self.cfg.keep_wifi_powersave || f.keep_wifi;
                f.offline_cores = self.cfg.offline_cores;
            }
            if mode == CarryKind::Off {
                f.usb_cut = false;
                if f.hotel_router {
                    f.hotel_router = false;
                    out.push(Effect::HotelRouter(false));
                }
                if f.pretrip_charge {
                    // Back home: the battery health limit is back.
                    f.pretrip_charge = false;
                    out.push(Effect::ChargeLimit(self.cfg.charge_limit_pct));
                }
            }
            old
        };
        self.publish();
        self.persist();
        match mode {
            CarryKind::School => {
                // Screen off now; the plan does the rest (mute, amp, mic, camera, radar, radios, ports, CPU).
                school::request_sleep();
                out.push(Effect::Emit(Event::Toast(
                    "School Carry Mode: silent, screen off. One knob click wakes it.".into(),
                )));
            }
            CarryKind::General => out.push(Effect::Emit(Event::Toast("Carry Mode on".into()))),
            CarryKind::Off => out.push(Effect::Emit(Event::Toast(if old == CarryKind::General {
                "Welcome home: everything is back on".into()
            } else {
                "School Carry Mode off".into()
            }))),
        }
        out.push(Effect::Emit(Event::Carry(self.view())));
        out
    }

    /// One of the Carry Mode controls. `value`: "on" / "off" / "" (toggle), or the choice for "monitor".
    pub fn action(&self, action: &str, value: &str) -> Vec<Effect> {
        let mut out = Vec::new();
        let pick = |cur: bool| match value {
            "on" | "true" | "1" => true,
            "off" | "false" | "0" => false,
            _ => !cur,
        };
        {
            let mut f = self.flags.lock().unwrap();
            let general = f.mode == CarryKind::General;
            match action {
                // Before leaving home: lift the battery health limit; it comes back with "Welcome Home".
                "pretrip" => {
                    f.pretrip_charge = pick(f.pretrip_charge);
                    out.push(Effect::ChargeLimit(if f.pretrip_charge {
                        100
                    } else {
                        self.cfg.charge_limit_pct
                    }));
                }
                "usb" => {
                    let want = pick(f.usb_on);
                    if want && f.usb_cut {
                        out.push(Effect::Emit(Event::Toast(format!(
                            "Battery at {:.0} % or less: phone charging stays off",
                            self.cfg.usb_cut_percent
                        ))));
                    } else {
                        f.usb_on = want;
                    }
                }
                "deep_off" => out.push(Effect::Shutdown("Deep Off")),
                "keep_wifi" => f.keep_wifi = pick(f.keep_wifi),
                "trip_card" => out.push(Effect::Emit(Event::TripCard(trip_card(&self.cfg.trip)))),
                _ if !general => out.push(Effect::Emit(Event::Toast(
                    "Switch Carry Mode on first".into(),
                ))),
                "sun_boost" => f.sun_boost = pick(f.sun_boost),
                "offline_first" => {
                    f.offline_first = pick(f.offline_first);
                    f.offline_auto = false;
                }
                "screen_off_audio" => {
                    f.screen_off_audio = pick(f.screen_off_audio);
                    if f.screen_off_audio {
                        school::request_sleep();
                    }
                }
                "cinema" => {
                    f.monitor_choice = "cinema".into();
                    out.push(Effect::Send(Command::CinemaScan));
                }
                "monitor" => match value {
                    "cinema" => {
                        f.monitor_choice = "cinema".into();
                        out.push(Effect::Emit(Event::MonitorPicker(false)));
                        out.push(Effect::Send(Command::CinemaScan));
                    }
                    "desktop" => {
                        f.monitor_choice = "desktop".into();
                        out.push(Effect::Emit(Event::MonitorPicker(false)));
                        out.push(Effect::Send(Command::EnterDesktopMode));
                    }
                    _ => out.push(Effect::Emit(Event::MonitorPicker(false))),
                },
                "hotel_router" => {
                    f.hotel_router = pick(f.hotel_router);
                    out.push(Effect::HotelRouter(f.hotel_router));
                }
                "captive" => out.push(Effect::ProbeCaptive),
                "privacy_lock" => {
                    f.privacy_lock = pick(f.privacy_lock);
                    if f.privacy_lock {
                        out.push(Effect::PrivacyLock);
                    }
                }
                other => tracing::debug!("carry: unknown action {other}"),
            }
        }
        self.publish();
        self.persist();
        out.push(Effect::Emit(Event::Carry(self.view())));
        out
    }

    /// New battery numbers: the power-bank cut, the watts estimate.
    pub fn on_power(&self, p: &PowerInfo) -> Vec<Effect> {
        let mut out = Vec::new();
        let on_battery = crate::services::guards::on_battery(p);
        let mut f = self.flags.lock().unwrap();
        let mut l = self.live.lock().unwrap();
        l.power = p.clone();
        let usb_live = f.usb_on && !f.usb_cut;
        l.usb_watts = l.usb_est.update(usb_live, p.watts);
        if p.available && f.mode != CarryKind::Off {
            if !usb_allowed(on_battery, p.percent, self.cfg.usb_cut_percent) && !f.usb_cut {
                f.usb_cut = true;
                out.push(Effect::Emit(Event::UrgentAlert {
                    title: "Battery low".into(),
                    body: format!(
                        "{:.0} % left: phone charging is off so the HomePod stays alive.",
                        p.percent
                    ),
                }));
            } else if !on_battery && f.usb_cut {
                f.usb_cut = false;
            }
        }
        out
    }

    /// The periodic check: thermal guard, auto power-off, welcome home, tethering, the external screen.
    pub fn tick(
        &self,
        now_unix: i64,
        temp_c: Option<f32>,
        home: HomeSignals,
        tethered: bool,
        hdmi: bool,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        let (mode, since, leave, hdmi_new, tether_new) = {
            let mut f = self.flags.lock().unwrap();
            let mut l = self.live.lock().unwrap();
            l.temp_c = temp_c;
            let hdmi_new = hdmi && !l.hdmi;
            let tether_new = tethered && !l.tethered;
            l.hdmi = hdmi;
            l.tethered = tethered;
            let mode_now = f.mode;
            let leave = f
                .away
                .update(mode_now, home, self.cfg.school_auto_exit_on_wall_power);
            (f.mode, f.since_unix, leave, hdmi_new, tether_new)
        };
        if mode == CarryKind::Off {
            return out;
        }
        match thermal_action(temp_c, self.cfg.thermal_warn_c, self.cfg.thermal_off_c) {
            Thermal::Shutdown => {
                out.push(Effect::Shutdown("68 °C inside the case"));
                return out;
            }
            Thermal::Warn => {
                let mut l = self.live.lock().unwrap();
                if !l.thermal_warned && mode == CarryKind::General {
                    l.thermal_warned = true;
                    out.push(Effect::Emit(Event::UrgentAlert { title: "Getting hot".into(), body: format!("{:.0} °C. Take the HomePod out of the bag or the sun; it powers off at {:.0} °C.", temp_c.unwrap_or(0.0), self.cfg.thermal_off_c) }));
                }
            }
            Thermal::Ok => {
                if temp_c.is_some_and(|t| t < self.cfg.thermal_warn_c - 4.0) {
                    self.live.lock().unwrap().thermal_warned = false;
                }
            }
        }
        if mode == CarryKind::School && auto_off_due(since, now_unix, self.cfg.carry_auto_off_hours)
        {
            out.push(Effect::Shutdown("School Carry Mode time limit"));
            return out;
        }
        if leave {
            return self.set_mode(CarryKind::Off, now_unix);
        }
        if mode == CarryKind::General {
            if hdmi_new {
                // An external screen in Carry Mode: ask what it is for.
                out.push(Effect::Emit(Event::MonitorPicker(true)));
            }
            if tether_new {
                out.push(Effect::Emit(Event::Toast(
                    "iPhone hotspot over USB connected".into(),
                )));
            }
        }
        out
    }

    /// The connection came or went: offline-first follows it by itself in Carry Mode.
    pub fn on_offline(&self, offline: bool) -> bool {
        let mut f = self.flags.lock().unwrap();
        if f.mode != CarryKind::General {
            return false;
        }
        let changed = if offline && !f.offline_first {
            f.offline_first = true;
            f.offline_auto = true;
            true
        } else if !offline && f.offline_first && f.offline_auto {
            f.offline_first = false;
            f.offline_auto = false;
            true
        } else {
            false
        };
        drop(f);
        if changed {
            self.publish();
        }
        changed
    }

    pub(super) fn set_captive(&self, url: String) {
        self.live.lock().unwrap().captive_url = url;
    }
}
