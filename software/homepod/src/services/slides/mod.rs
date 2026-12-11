//! Data behind the top-level slides of the touchscreen carousel.
//!
//! - **Notification feed**: one list, newest first, at most [`FEED_MAX`] entries, kept in
//!   `<data_dir>/state/notifications.json`. Fed from `Event::UrgentAlert`, reminders that fire,
//!   parcel status changes, `Event::Notification` (PC link, Matrix, watchdog, …), price alerts and
//!   [`push`] for any other service. Toasts are not feed items.
//! - **Cheat sheets**: `.md .txt .png .jpg .jpeg` files in `<data_dir>/cheatsheets/`. Markdown is
//!   turned into simple blocks ([`parse_markdown`]) that the UI draws as styled text. Two starter sheets
//!   are written the first time the folder is created.
//! - **Stream Deck**: tiles in `<data_dir>/state/deck.json`. Wake-on-LAN is sent from here (UDP magic
//!   packet to `[desktop] pc_mac`); PC-side actions go out as `Command::PcMacro` / `Command::PcRestart`.
//! - **Markets**: FX from frankfurter.app and a watchlist (`<data_dir>/state/watchlist.json`) quoted
//!   from Yahoo Finance's chart endpoint. Quotes refresh every few minutes, and only while the slide
//!   was looked at recently; the last values (with their time) are kept in `state/quotes.json`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Command, Event, PackageItem, PackageStatus, Ringing};
use crate::config::Config;
use crate::services::ServiceState;

mod cheatsheets;
mod deck;
mod feed;
mod markdown;
mod markets;
mod service;

pub use self::cheatsheets::*;
pub use self::deck::*;
pub use self::feed::*;
pub use self::markdown::*;
pub use self::markets::*;
pub use self::service::*;

/// Most entries the feed keeps (the oldest fall off).

/// What a tile does.

#[cfg(test)]
mod tests;
