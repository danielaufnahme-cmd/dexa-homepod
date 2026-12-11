//! The command listener of the USB import: drive notice, scan, start and cancel.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::bus::{Command, Event};
use crate::services::ServiceState;

use super::import::{emit_progress, run_import};
use super::list::videos_on;
use super::*;

/// Start the USB import listener.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // The notice: a newly listed drive with videos on it.
    let st1 = st.clone();
    let mut events = st.bus.subscribe();
    rt.spawn(async move {
        let mut known: BTreeSet<String> = BTreeSet::new();
        loop {
            match events.recv().await {
                Ok(Event::UsbDrives(list)) => {
                    let now: BTreeSet<String> = list.iter().map(|d| d.device.clone()).collect();
                    for d in list.into_iter().filter(|d| !known.contains(&d.device)) {
                        let st = st1.clone();
                        tokio::task::spawn_blocking(move || {
                            let count = videos_on(&d);
                            if count > 0 {
                                st.bus.emit(Event::UsbVideosFound {
                                    device: d.device.clone(),
                                    label: d.label_or_device(),
                                    count: count as u32,
                                });
                            }
                        });
                    }
                    known = now;
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::UsbImportScan | Command::UsbImportStart { .. })
                    if !crate::services::lock::allowed(crate::services::lock::Area::Usb) =>
                {
                    st.bus
                        .emit(Event::Toast("Locked: use Face ID or your PIN".into()));
                }
                Ok(Command::UsbImportScan) => {
                    let st = st.clone();
                    tokio::spawn(async move {
                        let drives = crate::services::usbdrives::list().await.unwrap_or_default();
                        let (m, s) = st.tools.cinema.roots();
                        let list = tokio::task::spawn_blocking(move || build_list(&drives, &m, &s))
                            .await
                            .unwrap_or_default();
                        st.bus.emit(Event::UsbImportList(list));
                    });
                }
                Ok(Command::UsbImportStart { ids }) => {
                    let Some(guard) = BusyGuard::take() else {
                        st.bus
                            .emit(Event::Toast("An import is already running".into()));
                        continue;
                    };
                    CANCEL.store(false, Ordering::SeqCst);
                    let st = st.clone();
                    tokio::spawn(async move {
                        let drives = crate::services::usbdrives::list().await.unwrap_or_default();
                        let (m, s) = st.tools.cinema.roots();
                        let bus = st.bus.clone();
                        let done = tokio::task::spawn_blocking(move || {
                            let _guard = guard;
                            run_import(&bus, &drives, &m, &s, &ids)
                        })
                        .await
                        .unwrap_or_default();
                        emit_progress(&st.bus, &done);
                        st.bus.emit(Event::Toast(done.message.clone()));
                        let st2 = st.clone();
                        let _ = tokio::task::spawn_blocking(move || st2.tools.cinema.scan()).await;
                    });
                }
                Ok(Command::UsbImportCancel) => CANCEL.store(true, Ordering::SeqCst),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
