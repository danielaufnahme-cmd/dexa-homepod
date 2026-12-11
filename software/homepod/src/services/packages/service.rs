//! The parcel store: `<data_dir>/state/packages.json`, adding and updating parcels, and the events they send.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use anyhow::Result;
use chrono::Local;
use serde::{Deserialize, Serialize};

use super::shipping_email::clip_label;
use super::status::{rank, should_advance};
use super::tracking::carrier_of_number;
use crate::bus::{Bus, Command, Event, PackageItem, PackageStatus};

const KEEP_DELIVERED_DAYS: i64 = 30;
const MAX_SEEN_UIDS: usize = 500;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    next_id: u64,
    items: Vec<PackageItem>,
    /// Email UIDs already looked at.
    #[serde(default)]
    seen_uids: Vec<u64>,
}

pub struct PackageService {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<Store>,
    /// Night mode: status changes still show on screen but are not spoken.
    quiet: AtomicBool,
}

fn normalize_tracking(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase()
}

impl PackageService {
    pub fn new_in(bus: Bus, data_dir: &std::path::Path) -> Self {
        let path = data_dir.join("state").join("packages.json");
        let mut store: Store = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        store.next_id = store
            .next_id
            .max(store.items.iter().map(|i| i.id).max().unwrap_or(0) + 1);
        Self {
            bus,
            path,
            inner: Mutex::new(store),
            quiet: AtomicBool::new(false),
        }
    }

    fn persist(&self, store: &Store) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn set_quiet(&self, quiet: bool) {
        self.quiet.store(quiet, Ordering::Relaxed);
    }

    /// Active parcels first (most urgent on top), then delivered ones, newest first.
    pub fn list(&self) -> Vec<PackageItem> {
        let mut items = self.inner.lock().unwrap().items.clone();
        items.sort_by(|a, b| {
            let done = |i: &PackageItem| i.status == PackageStatus::Delivered;
            done(a)
                .cmp(&done(b))
                .then(rank(b.status).cmp(&rank(a.status)))
                .then(b.updated.cmp(&a.updated))
        });
        items
    }

    /// Tell the screen the parcel list. While the privacy lock is closed the list is empty, like the tunnels list.
    pub fn emit(&self) {
        let visible = crate::services::lock::allowed(crate::services::lock::Area::Packages);
        self.bus.emit(Event::PackagesUpdated(if visible {
            self.list()
        } else {
            Vec::new()
        }));
    }

    fn announce(&self, item: &PackageItem) {
        // Do Not Disturb: the parcel list still updates, but no toast, wake-up or spoken line.
        // Privacy lock: no parcel names on the screen or out loud while the area is closed.
        if self.bus.dnd() || !crate::services::lock::allowed(crate::services::lock::Area::Packages)
        {
            return;
        }
        self.bus.emit(Event::Toast(format!(
            "{} — {}",
            item.label,
            item.status.text()
        )));
        if matches!(
            item.status,
            PackageStatus::OutForDelivery | PackageStatus::Delivered | PackageStatus::Exception
        ) {
            self.bus.emit(Event::WakeScreen);
            if !self.quiet.load(Ordering::Relaxed) {
                let line = match item.status {
                    PackageStatus::OutForDelivery => {
                        format!("Your parcel, {}, is out for delivery today.", item.label)
                    }
                    PackageStatus::Delivered => {
                        format!("Your parcel, {}, was delivered.", item.label)
                    }
                    _ => format!(
                        "There is a delivery problem with your parcel, {}.",
                        item.label
                    ),
                };
                self.bus.send(Command::Speak(line));
            }
        }
    }

    /// Add a parcel, or update the one with the same tracking number. Returns it and whether it is new.
    pub fn upsert(
        &self,
        carrier: &str,
        tracking: &str,
        label: &str,
        status: Option<PackageStatus>,
        source: &str,
    ) -> Result<(PackageItem, bool)> {
        let tracking = normalize_tracking(tracking);
        anyhow::ensure!(
            (4..=40).contains(&tracking.len()),
            "A tracking number has 4 to 40 characters"
        );
        anyhow::ensure!(
            tracking
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "A tracking number has only letters, digits and dashes"
        );
        let label = clip_label(label);
        let mut store = self.inner.lock().unwrap();
        let (item, is_new, changed) =
            if let Some(item) = store.items.iter_mut().find(|i| i.tracking == tracking) {
                let mut changed = false;
                if let Some(new) = status.filter(|s| should_advance(item.status, *s)) {
                    item.status = new;
                    item.updated = Local::now();
                    changed = true;
                }
                if source == "manual" && !label.is_empty() && item.label != label {
                    item.label = label;
                }
                (item.clone(), false, changed)
            } else {
                let carrier = match carrier.trim() {
                    "" => carrier_of_number(&tracking)
                        .filter(|c| !c.is_empty())
                        .unwrap_or("Post")
                        .to_owned(),
                    c => c.chars().take(24).collect(),
                };
                let id = store.next_id.max(1);
                store.next_id = id + 1;
                let item = PackageItem {
                    id,
                    carrier,
                    tracking,
                    label: if label.is_empty() {
                        "Parcel".into()
                    } else {
                        label
                    },
                    status: status.unwrap_or(PackageStatus::Unknown),
                    source: source.to_owned(),
                    updated: Local::now(),
                    note: String::new(),
                };
                store.items.push(item.clone());
                (item, true, false)
            };
        self.persist(&store)?;
        drop(store);
        self.emit();
        if changed
            || (is_new
                && matches!(
                    item.status,
                    PackageStatus::OutForDelivery | PackageStatus::Delivered
                ))
        {
            self.announce(&item);
        }
        Ok((item, is_new))
    }

    /// Change the label, carrier or status of one parcel by hand.
    pub fn edit(
        &self,
        id: u64,
        label: Option<&str>,
        carrier: Option<&str>,
        status: Option<PackageStatus>,
    ) -> Result<Option<PackageItem>> {
        let mut store = self.inner.lock().unwrap();
        let Some(item) = store.items.iter_mut().find(|i| i.id == id) else {
            return Ok(None);
        };
        if let Some(l) = label.map(clip_label).filter(|l| !l.is_empty()) {
            item.label = l;
        }
        if let Some(c) = carrier.map(str::trim).filter(|c| !c.is_empty()) {
            item.carrier = c.chars().take(24).collect();
        }
        let mut changed = false;
        if let Some(s) = status.filter(|s| *s != item.status) {
            item.status = s;
            item.updated = Local::now();
            changed = true;
        }
        let item = item.clone();
        self.persist(&store)?;
        drop(store);
        self.emit();
        if changed {
            self.announce(&item);
        }
        Ok(Some(item))
    }

    pub fn remove(&self, id: u64) -> Result<bool> {
        let mut store = self.inner.lock().unwrap();
        let before = store.items.len();
        store.items.retain(|i| i.id != id);
        let removed = store.items.len() != before;
        if removed {
            self.persist(&store)?;
            drop(store);
            self.emit();
        }
        Ok(removed)
    }

    /// A status read from the carrier. `note` is kept for the panel.
    pub(super) fn set_polled(&self, id: u64, status: Option<PackageStatus>, note: &str) {
        let mut store = self.inner.lock().unwrap();
        let Some(item) = store.items.iter_mut().find(|i| i.id == id) else {
            return;
        };
        let advance = status.filter(|s| should_advance(item.status, *s));
        if advance.is_none() && item.note == note {
            return;
        }
        item.note = note.to_owned();
        if let Some(s) = advance {
            item.status = s;
            item.updated = Local::now();
        }
        let item = item.clone();
        let _ = self.persist(&store);
        drop(store);
        self.emit();
        if advance.is_some() {
            self.announce(&item);
        }
    }

    pub(super) fn unseen(&self, uids: &[u64]) -> Vec<u64> {
        let store = self.inner.lock().unwrap();
        uids.iter()
            .copied()
            .filter(|u| !store.seen_uids.contains(u))
            .collect()
    }

    pub(super) fn mark_seen(&self, uid: u64) {
        let mut store = self.inner.lock().unwrap();
        store.seen_uids.push(uid);
        let extra = store.seen_uids.len().saturating_sub(MAX_SEEN_UIDS);
        store.seen_uids.drain(..extra);
        let _ = self.persist(&store);
    }

    /// Drop parcels delivered long ago.
    pub(super) fn prune(&self) {
        let limit = Local::now() - chrono::Duration::days(KEEP_DELIVERED_DAYS);
        let mut store = self.inner.lock().unwrap();
        let before = store.items.len();
        store
            .items
            .retain(|i| i.status != PackageStatus::Delivered || i.updated > limit);
        if store.items.len() != before {
            let _ = self.persist(&store);
            drop(store);
            self.emit();
        }
    }
}
