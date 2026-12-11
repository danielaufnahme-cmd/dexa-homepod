//! Carry runtime loop: reads the sensors and applies the effects.

use super::*;

pub(super) const CAPTIVE_PROBE: &str = "http://connectivitycheck.gstatic.com/generate_204";

pub(super) async fn probe_captive() -> Option<String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let resp = http.get(CAPTIVE_PROBE).send().await.ok()?;
    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    captive_from_response(resp.status().as_u16(), location.as_deref(), CAPTIVE_PROBE)
}

pub(super) async fn current_ssid() -> Option<String> {
    let out = tokio::process::Command::new("iwgetid")
        .arg("-r")
        .output()
        .await
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

pub(super) async fn home_signals(st: &ServiceState, power: &PowerInfo) -> HomeSignals {
    let cfg = &st.carry.cfg;
    let wall_power = power.available && !crate::services::guards::on_battery(power);
    let mut home = HomeSignals {
        wall_power,
        ..Default::default()
    };
    // Radios are blocked in the school bag: nothing to ask.
    if st.carry.mode() != CarryKind::General {
        return home;
    }
    if !cfg.home_ssids.is_empty() {
        if let Some(ssid) = current_ssid().await {
            home.home_wifi = cfg.home_ssids.iter().any(|h| h == &ssid);
        }
    }
    if !cfg.home_gateway.trim().is_empty() {
        home.home_ethernet = crate::services::netsetup::default_gateway()
            .await
            .is_some_and(|g| g == cfg.home_gateway.trim());
    }
    home
}

pub(super) async fn run_effects(st: &Arc<ServiceState>, effects: Vec<Effect>) {
    for e in effects {
        match e {
            Effect::Emit(ev) => st.bus.emit(ev),
            Effect::Send(c) => st.bus.send(c),
            Effect::Shutdown(why) => crate::services::power_save::shutdown_now(&st.bus, why),
            Effect::ChargeLimit(pct) => crate::services::power::set_charge_limit(pct),
            Effect::HotelRouter(on) => {
                let result = async {
                    let msg = crate::services::netsetup::hotspot_toggle(
                        &st.net,
                        &st.config,
                        &st.data_dir,
                        on,
                    )
                    .await?;
                    if on {
                        let _ = crate::services::netsetup::adblock("on").await;
                        if st.carry.cfg.hotel_exit_node {
                            let _ = crate::services::netsetup::exit_node(true).await;
                        }
                    }
                    anyhow::Ok(msg)
                }
                .await;
                match result {
                    Ok(msg) if on => st.bus.emit(Event::Toast(format!("{msg} Ad-block on."))),
                    Ok(msg) => st.bus.emit(Event::Toast(msg)),
                    Err(e) => st.bus.emit(Event::Toast(format!("Hotel Wi-Fi: {e}"))),
                }
            }
            Effect::ProbeCaptive => {
                let found = probe_captive().await;
                st.carry.set_captive(found.clone().unwrap_or_default());
                st.bus.emit(Event::Toast(match found {
                    Some(_) => {
                        "This network wants a sign-in: open the page shown on the Carry tile".into()
                    }
                    None => "No sign-in page found".into(),
                }));
                st.carry.emit();
            }
            Effect::PrivacyLock => match crate::services::lock::global() {
                Some(lock) if lock.has_pin() => {
                    use crate::services::lock::Area;
                    let mut areas: Vec<Area> = lock
                        .info()
                        .areas
                        .iter()
                        .filter_map(|a| Area::parse(a))
                        .collect();
                    for a in [
                        Area::Meetings,
                        Area::Receipts,
                        Area::Emails,
                        Area::Tunnels,
                        Area::Desktop,
                    ] {
                        if !areas.contains(&a) {
                            areas.push(a);
                        }
                    }
                    lock.set_options(Some(areas), None, None, None, None);
                    st.bus.send(Command::LockNow);
                }
                _ => st
                    .bus
                    .emit(Event::Toast("Set a 4-digit PIN in Settings first".into())),
            },
        }
    }
}
