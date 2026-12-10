//! Web Control Panel API: parcels, travel board, Face-ID reminders, backup and flashcards.
//!
//! - `GET /api/packages`                  parcels (+ `status_text`, `track_url`) and the headline
//! - `POST /api/packages`                 `{id?, tracking, carrier, label, status}`: with `id` edit, else add
//! - `DELETE /api/packages?id=`           remove a parcel
//! - `GET /api/travel`                    trips (+ `countdown`) and the travel settings
//! - `POST /api/travel`                   `{settings:{..}}`, or a trip `{id?, kind, code, title, origin, destination, depart, ..}`
//! - `DELETE /api/travel?id=`             remove a trip
//! - `GET /api/reminders`                 pending Face-ID reminders
//! - `DELETE /api/reminders?id=`          cancel one
//! - `GET /api/backup/status`             backup settings, last run and `running`
//! - `POST /api/backup/config`            `{enabled?, time?, mode?, remote?}`
//! - `POST /api/backup/run`               start a backup now
//! - `GET /api/study/decks[?slug=]`       deck list with counts, or one full deck
//! - `POST /api/study/decks`              `{slug?, title, language, cards:[{id?, question, answer}]}`: with `slug` update, else create
//! - `DELETE /api/study/decks?slug=[&card=N]`  delete a deck or one card

use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDateTime};
use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::{PackageItem, TripItem};
use crate::services::travel::TripPatch;
use crate::services::web_panel::{bad_request, ok, respond_json, Request};
use crate::services::{backup, packages, study, travel, ServiceState};

async fn not_found(stream: &mut TcpStream, what: &str) -> anyhow::Result<()> {
    respond_json(
        stream,
        "404 Not Found",
        &json!({"error": format!("No such {what}")}),
    )
    .await
}

/// Departure text from the panel (`2026-03-01T14:30`) or an RFC 3339 time.
fn parse_depart(text: &str) -> Option<DateTime<Local>> {
    let t = text.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Some(d.with_timezone(&Local));
    }
    let naive = NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S"))
        .ok()?;
    naive.and_local_timezone(Local).earliest()
}

/// Build a trip patch field by field from the panel's JSON (only the keys that are present).
fn trip_patch(v: &Value) -> Result<TripPatch, String> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let depart = match v
        .get("depart")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        Some(d) => Some(parse_depart(d).ok_or("Use a departure like 2026-03-01T14:30")?),
        None => None,
    };
    let int = |k: &str| {
        v.get(k).and_then(|n| {
            n.as_i64()
                .or_else(|| n.as_str().and_then(|t| t.trim().parse().ok()))
        })
    };
    Ok(TripPatch {
        kind: s("kind"),
        code: s("code"),
        title: s("title"),
        origin: s("origin"),
        destination: s("destination"),
        depart,
        terminal: s("terminal"),
        gate: s("gate"),
        platform: s("platform"),
        delay_min: int("delay_min").map(|n| n.clamp(-1440, 1440) as i32),
        cancelled: v.get("cancelled").and_then(Value::as_bool),
        travel_min: int("travel_min").map(|n| n.clamp(0, 1440) as u32),
    })
}

fn package_json(p: &PackageItem) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
    v["status_text"] = json!(p.status.text());
    v["track_url"] = json!(packages::track_url(p));
    v
}

fn trip_json(t: &TripItem, now: DateTime<Local>) -> Value {
    let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
    v["countdown"] = json!(travel::countdown_text(t.leave_by, now));
    v
}

fn decks_json(decks: &[study::Deck], now: DateTime<Local>) -> Value {
    let list: Vec<Value> = decks
        .iter()
        .map(|d| {
            let due = d.cards.iter().filter(|c| c.next_due.map_or(true, |t| t <= now)).count();
            json!({"slug": d.slug, "title": d.title, "language": d.language, "created": d.created, "cards": d.cards.len(), "due": due})
        })
        .collect();
    json!({ "decks": list })
}

fn id_param(req: &Request, key: &str) -> Option<u64> {
    req.param(key).trim().parse().ok()
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let text = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or("");
    match (req.method.as_str(), req.path.as_str()) {
        // ---- parcels
        ("GET", "/api/packages") => {
            let items = st.packages.list();
            let body = json!({"packages": items.iter().map(package_json).collect::<Vec<_>>(), "headline": packages::headline(&items)});
            respond_json(stream, "200 OK", &body).await?;
        }
        ("POST", "/api/packages") => {
            let status_text = text("status").trim();
            let status = if status_text.is_empty() {
                None
            } else {
                packages::parse_status(status_text)
            };
            if !status_text.is_empty() && status.is_none() {
                bad_request(stream, "Unknown status").await?;
            } else if let Some(id) = v.get("id").and_then(Value::as_u64) {
                let opt = |k: &str| v.get(k).and_then(Value::as_str);
                match st.packages.edit(id, opt("label"), opt("carrier"), status) {
                    Ok(Some(p)) => respond_json(stream, "200 OK", &package_json(&p)).await?,
                    Ok(None) => not_found(stream, "parcel").await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            } else if text("tracking").trim().is_empty() {
                bad_request(stream, "Enter a tracking number").await?;
            } else {
                match st.packages.upsert(
                    text("carrier").trim(),
                    text("tracking").trim(),
                    text("label").trim(),
                    status,
                    "manual",
                ) {
                    Ok((p, _)) => respond_json(stream, "200 OK", &package_json(&p)).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            }
        }
        ("DELETE", "/api/packages") => match id_param(req, "id").map(|id| st.packages.remove(id)) {
            Some(Ok(true)) => ok(stream).await?,
            Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
            _ => not_found(stream, "parcel").await?,
        },

        // ---- travel board
        ("GET", "/api/travel") => {
            let now = Local::now();
            let body = json!({"trips": st.travel.list().iter().map(|t| trip_json(t, now)).collect::<Vec<_>>(), "settings": st.travel.settings()});
            respond_json(stream, "200 OK", &body).await?;
        }
        ("POST", "/api/travel") => {
            if let Some(settings) = v.get("settings") {
                match st.travel.set_settings(settings) {
                    Ok(s) => respond_json(stream, "200 OK", &serde_json::to_value(s)?).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            } else {
                match trip_patch(&v) {
                    Err(msg) => bad_request(stream, &msg).await?,
                    Ok(patch) => {
                        if let Some(id) = v.get("id").and_then(Value::as_u64) {
                            match st.travel.edit(id, &patch) {
                                Ok(Some(t)) => {
                                    respond_json(stream, "200 OK", &trip_json(&t, Local::now()))
                                        .await?
                                }
                                Ok(None) => not_found(stream, "trip").await?,
                                Err(e) => bad_request(stream, &e.to_string()).await?,
                            }
                        } else {
                            match st.travel.add(&patch, "manual", "") {
                                Ok(t) => {
                                    respond_json(stream, "200 OK", &trip_json(&t, Local::now()))
                                        .await?
                                }
                                Err(e) => bad_request(stream, &e.to_string()).await?,
                            }
                        }
                    }
                }
            }
        }
        ("DELETE", "/api/travel") => match id_param(req, "id").map(|id| st.travel.remove(id)) {
            Some(Ok(true)) => ok(stream).await?,
            Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
            _ => not_found(stream, "trip").await?,
        },

        // ---- Face-ID reminders
        ("GET", "/api/reminders") => {
            let list: Vec<Value> = st
                .timers
                .context_reminders()
                .iter()
                .map(|r| json!({"id": r.id, "text": r.text, "trigger": r.trigger.describe()}))
                .collect();
            respond_json(stream, "200 OK", &json!({ "reminders": list })).await?;
        }
        ("DELETE", "/api/reminders") => {
            match id_param(req, "id").map(|id| st.timers.cancel_reminder(id)) {
                Some(Ok(true)) => ok(stream).await?,
                Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
                _ => not_found(stream, "reminder").await?,
            }
        }

        // ---- backup
        ("GET", "/api/backup/status") => {
            let mut body = serde_json::to_value(st.backup.config())?;
            body["running"] = json!(st.backup.is_running());
            respond_json(stream, "200 OK", &body).await?;
        }
        ("POST", "/api/backup/config") => {
            let opt = |k: &str| v.get(k).and_then(Value::as_str);
            match st.backup.set_config(
                v.get("enabled").and_then(Value::as_bool),
                opt("time"),
                opt("mode"),
                opt("remote"),
            ) {
                Ok(c) => respond_json(stream, "200 OK", &serde_json::to_value(c)?).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("POST", "/api/backup/run") => {
            let cfg = st.backup.config();
            if st.backup.is_running() {
                bad_request(stream, "A backup is already running").await?;
            } else if let Err(e) = backup::check_remote(&cfg.mode, &cfg.remote) {
                bad_request(stream, &e.to_string()).await?;
            } else {
                backup::spawn_run(st);
                respond_json(stream, "200 OK", &json!({"ok": true, "started": true})).await?;
            }
        }

        // ---- flashcards
        ("GET", "/api/study/decks") => match req.param("slug") {
            "" => {
                respond_json(
                    stream,
                    "200 OK",
                    &decks_json(&st.study.list(), Local::now()),
                )
                .await?
            }
            slug => match st.study.deck(slug) {
                Some(d) => respond_json(stream, "200 OK", &serde_json::to_value(d)?).await?,
                None => not_found(stream, "deck").await?,
            },
        },
        ("POST", "/api/study/decks") => {
            let cards: Vec<(Option<u64>, String, String)> = v
                .get("cards")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|c| {
                            (
                                c.get("id").and_then(Value::as_u64),
                                c.get("question")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_owned(),
                                c.get("answer")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_owned(),
                            )
                        })
                        .filter(|(_, q, a)| !q.is_empty() && !a.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let slug = text("slug");
            if text("title").trim().is_empty() {
                bad_request(stream, "Give the deck a title").await?;
            } else if cards.is_empty() {
                bad_request(
                    stream,
                    "Add at least one card with a question and an answer",
                )
                .await?;
            } else if !slug.is_empty() {
                match st.study.update(
                    slug,
                    Some(text("title")),
                    Some(text("language")),
                    Some(&cards),
                ) {
                    Ok(Some(d)) => {
                        respond_json(stream, "200 OK", &serde_json::to_value(d)?).await?
                    }
                    Ok(None) => not_found(stream, "deck").await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            } else {
                let pairs: Vec<(String, String)> =
                    cards.into_iter().map(|(_, q, a)| (q, a)).collect();
                match st.study.create(text("title"), text("language"), &pairs) {
                    Ok(d) => respond_json(stream, "200 OK", &serde_json::to_value(d)?).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                }
            }
        }
        ("DELETE", "/api/study/decks") => {
            let slug = req.param("slug");
            let card = req.param("card");
            let result = if !study::is_safe_slug(slug) {
                Ok(false)
            } else if card.is_empty() {
                st.study.delete(slug)
            } else {
                match card.parse::<u64>() {
                    Ok(n) => st.study.delete_card(slug, n),
                    Err(_) => Ok(false),
                }
            };
            match result {
                Ok(true) => ok(stream).await?,
                Ok(false) => {
                    not_found(stream, if card.is_empty() { "deck" } else { "card" }).await?
                }
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        _ => return crate::services::web_radar::route(req, stream, st).await,
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Timelike};

    #[test]
    fn departure_accepts_panel_and_rfc3339_text() {
        let d = parse_depart("2026-03-01T14:30").unwrap();
        assert_eq!((d.hour(), d.minute()), (14, 30));
        let r = parse_depart("2026-03-01T14:30:00+00:00").unwrap();
        assert_eq!(r.timestamp(), 1772375400);
        assert!(parse_depart("tomorrow").is_none());
        assert!(parse_depart("").is_none());
    }

    #[test]
    fn trip_patch_only_sets_present_keys() {
        let p = trip_patch(&json!({"gate": "B7", "delay_min": "25", "depart": ""})).unwrap();
        assert_eq!(p.gate.as_deref(), Some("B7"));
        assert_eq!(p.delay_min, Some(25));
        assert!(p.depart.is_none() && p.code.is_none() && p.cancelled.is_none());
        assert!(trip_patch(&json!({"depart": "soon"})).is_err());
        assert_eq!(
            trip_patch(&json!({"delay_min": 99999})).unwrap().delay_min,
            Some(1440)
        );
    }

    #[test]
    fn deck_list_counts_due_cards() {
        let now = Local::now();
        let card = |id, due: Option<DateTime<Local>>| study::Card {
            id,
            question: "q".into(),
            answer: "a".into(),
            correct_count: 0,
            miss_count: 0,
            ease: 2.5,
            interval_days: 0.0,
            next_due: due,
        };
        let deck = study::Deck {
            slug: "x".into(),
            title: "X".into(),
            language: "English".into(),
            created: String::new(),
            cards: vec![
                card(1, None),
                card(2, Some(now - Duration::days(1))),
                card(3, Some(now + Duration::days(2))),
            ],
        };
        let v = decks_json(&[deck], now);
        assert_eq!(v["decks"][0]["cards"], 3);
        assert_eq!(v["decks"][0]["due"], 2);
    }

    #[test]
    fn parcel_json_adds_text_and_link() {
        let p = PackageItem {
            id: 1,
            carrier: "DHL".into(),
            tracking: "123".into(),
            label: "Pi".into(),
            status: crate::bus::PackageStatus::InTransit,
            source: "manual".into(),
            updated: Local::now(),
            note: String::new(),
        };
        let v = package_json(&p);
        assert_eq!(v["status_text"], "In Transit");
        assert!(v["track_url"].is_string());
        assert_eq!(v["tracking"], "123");
    }
}
