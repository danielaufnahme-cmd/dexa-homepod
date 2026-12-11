//! Home cards: agenda, parcels and trips.

use chrono::{DateTime, Local};
use slint::ComponentHandle;
use slint::{ModelRc, SharedString, VecModel};

use crate::bus::{AgendaItem, PackageItem, PackageStatus, TripItem};
use crate::ui::{MainWindow, Pack, ParcelRow, TripRow, KV};

use super::readouts::kv;

/// Rows that fit the agenda card with the mini player bar showing.
pub const AGENDA_ROWS: usize = 5;

pub fn apply_agenda(w: &MainWindow, events: &[AgendaItem], tasks: &[String]) {
    let pack = w.global::<Pack>();
    let ev: Vec<KV> = events
        .iter()
        .take(AGENDA_ROWS)
        .map(|e| kv(&e.time, e.title.clone()))
        .collect();
    let tk: Vec<SharedString> = tasks
        .iter()
        .take(AGENDA_ROWS)
        .map(SharedString::from)
        .collect();
    pack.set_agenda_events(ModelRc::new(VecModel::from(ev)));
    pack.set_agenda_tasks(ModelRc::new(VecModel::from(tk)));
}

/// Parcel rows that fit the Deliveries card under its headline line.
pub const PARCEL_ROWS: usize = 4;
/// Trips (two lines each) that fit the Travel Board card.
pub const TRIP_ROWS: usize = 3;

/// Deliveries card: headline, active count, up to `PARCEL_ROWS` rows (the list arrives sorted).
pub fn apply_packages(w: &MainWindow, items: &[PackageItem]) {
    let pack = w.global::<Pack>();
    let rows: Vec<ParcelRow> = items
        .iter()
        .take(PARCEL_ROWS)
        .map(|i| ParcelRow {
            label: if i.label.is_empty() {
                i.carrier.clone().into()
            } else {
                i.label.clone().into()
            },
            status: i.status.text().into(),
            tone: match i.status {
                PackageStatus::OutForDelivery => 1,
                PackageStatus::Delivered => 2,
                PackageStatus::Exception => 3,
                _ => 0,
            },
        })
        .collect();
    let active = items
        .iter()
        .filter(|i| i.status != PackageStatus::Delivered)
        .count();
    pack.set_parcels_headline(crate::services::packages::headline(items).into());
    pack.set_parcels_note(
        if items.is_empty() {
            String::new()
        } else {
            format!("{active} active")
        }
        .into(),
    );
    pack.set_parcels(ModelRc::new(VecModel::from(rows)));
}

/// "T2 · Gate B14" / "Platform 7": whatever of terminal, gate and platform is set.
fn trip_detail(t: &TripItem) -> String {
    let mut parts = Vec::new();
    if !t.terminal.is_empty() {
        parts.push(if t.terminal.to_lowercase().starts_with("terminal") {
            t.terminal.clone()
        } else {
            format!("T{}", t.terminal.trim_start_matches(['T', 't']))
        });
    }
    if !t.gate.is_empty() {
        parts.push(format!("Gate {}", t.gate));
    }
    if !t.platform.is_empty() {
        parts.push(format!("Platform {}", t.platform));
    }
    parts.join(" · ")
}

/// Travel Board card: up to `TRIP_ROWS` trips, soonest first.
pub fn apply_trips(w: &MainWindow, trips: &[TripItem], now: DateTime<Local>) {
    let pack = w.global::<Pack>();
    let rows: Vec<TripRow> = trips
        .iter()
        .take(TRIP_ROWS)
        .map(|t| {
            let title = if !t.code.is_empty() {
                t.code.clone()
            } else {
                t.title.clone()
            };
            let route = match (t.origin.is_empty(), t.destination.is_empty()) {
                (false, false) => format!("{} \u{2192} {}", t.origin, t.destination),
                (true, false) => t.destination.clone(),
                (false, true) => t.origin.clone(),
                _ => {
                    if t.code.is_empty() {
                        String::new()
                    } else {
                        t.title.clone()
                    }
                }
            };
            let time = if t.depart.date_naive() == now.date_naive() {
                t.depart.format("%H:%M").to_string()
            } else {
                t.depart.format("%a %H:%M").to_string()
            };
            let done = t.status == "Cancelled" || t.status == "Departed";
            TripRow {
                title: title.into(),
                route: route.into(),
                time: time.into(),
                detail: trip_detail(t).into(),
                status: t.status.clone().into(),
                late: t.status == "Cancelled" || t.delay_min > 0 || t.status.starts_with("Delayed"),
                countdown: if done {
                    String::new()
                } else {
                    crate::services::travel::countdown_text(t.leave_by, now)
                }
                .into(),
            }
        })
        .collect();
    pack.set_trips(ModelRc::new(VecModel::from(rows)));
}
