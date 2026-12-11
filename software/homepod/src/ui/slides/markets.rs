//! The markets tool: quote rows and the snapshot note.

use chrono::{DateTime, Local};
use slint::ComponentHandle;

use crate::services::slides::{MarketSnapshot, QuoteRow};
use crate::ui::{MainWindow, Pack, QuoteRowUi};

use super::format::{format_change, format_price, model, spark_path, when_unix};

pub fn quote_row(q: &QuoteRow, fx: bool, now: DateTime<Local>) -> QuoteRowUi {
    let has = q.at > 0 && q.price > 0.0;
    QuoteRowUi {
        symbol: q.symbol.clone().into(),
        name: if q.name.is_empty() {
            q.symbol.clone().into()
        } else {
            q.name.clone().into()
        },
        price: if has {
            format_price(q.price, fx).into()
        } else {
            "".into()
        },
        change: format_change(q.change_pct).into(),
        up: q.change_pct > 0.0,
        flat: q.change_pct.abs() < 0.005,
        spark: spark_path(&q.spark).into(),
        time: if has {
            when_unix(q.at, now).into()
        } else {
            "".into()
        },
        has_data: has,
    }
}

/// "Updated 14:05", "Offline · values from 13:40" or "Waiting for quotes".
pub fn markets_note(snap: &MarketSnapshot, now: DateTime<Local>) -> String {
    if snap.updated <= 0 {
        return "Waiting for quotes".into();
    }
    let when = when_unix(snap.updated, now);
    if snap.stale {
        format!("Offline · values from {when}")
    } else {
        format!("Updated {when}")
    }
}

pub fn apply_markets(w: &MainWindow, snap: &MarketSnapshot, now: DateTime<Local>) {
    let pack = w.global::<Pack>();
    pack.set_fx(model(
        snap.fx.iter().map(|q| quote_row(q, true, now)).collect(),
    ));
    pack.set_stocks(model(
        snap.stocks
            .iter()
            .map(|q| quote_row(q, false, now))
            .collect(),
    ));
    pack.set_markets_note(markets_note(snap, now).into());
    pack.set_markets_stale(snap.stale);
}
