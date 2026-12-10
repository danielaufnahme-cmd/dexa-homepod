//! Web Control Panel API for the daily helpers. Chained after `web_net`; `web_health` is the very end of the route chain.
//!
//! - `GET  /api/daily/code`                login code status (never the code itself) · `POST /api/daily/code/extend`
//! - `GET  /api/drop`                      last 20 QR drops and the PC clipboard · `POST /api/drop {text}` · `GET /api/drop/qr.png?id=`
//! - `GET  /api/clipboard/qr.png?index=`   QR of a PC clipboard entry · `POST /api/clipboard/send {index}` back to the PC
//! - `GET  /api/voicenotes`                PC inbox queue state · `POST /api/voicenotes {kind,text}` · `POST /api/voicenotes/flush`
//!                                         `POST /api/voicenotes/trim` (WAV body: cuts dead air, keeps it in notes/audio/)
//! - `GET  /api/pricewatch`                watched items · `POST /api/pricewatch {url,label,target_price,currency}`
//!                                         `POST /api/pricewatch/remove {id}` · `POST /api/pricewatch/check {id?}`
//! - `GET  /api/receipts`                  receipt vault · `GET /api/receipts/image?id=` · `POST /api/receipts/capture`
//!                                         `POST /api/receipts/update {id,...}` · `DELETE /api/receipts?id=`
//! - `GET  /api/guestwifi`                 guest Wi-Fi card · `GET /api/guestwifi/qr.png` · `POST /api/guestwifi/show`
//! - `GET  /api/birthdays`                 people and the next dates · `POST /api/birthdays {name,month,day,year?,check_in_days?}`
//!                                         `POST /api/birthdays/update {id,...}` · `POST /api/birthdays/contact {id}` · `DELETE /api/birthdays?id=`
//! - `GET  /api/callsign`                  "on a call" sign · `POST /api/callsign {on}` · `POST /api/callsign/record`
//! - `GET  /api/whereis`                   remembered places · `POST /api/whereis {item,place,photo?}` · `GET /api/whereis/photo?id=` · `DELETE /api/whereis?id=`
//! - `GET  /api/quick?q=`                  instant calculator / unit / time-zone answer · `POST /api/quick {q}` also shows it on the screen
//! - `GET  /api/news`                      cached digest and feed setup · `POST /api/news/refresh {topics?}`
//! - `GET  /api/alarm-wake`                per-alarm sunrise minutes and gentle volume ramp · `POST /api/alarm-wake {id,sunrise_minutes?,gentle_ramp?}`
//! - `GET  /api/voice-night`               softer night voice: profile now and settings
//!
//! Open to whoever can reach the panel's port, like the rest of the panel. Fetched pages and mail are never echoed.

use std::sync::Arc;

use serde_json::{json, Value};
use tokio::net::TcpStream;

use crate::bus::{Command, Event};
use crate::services::web_panel::{bad_request, ok, respond, respond_json, Request};
use crate::services::{
    birthdays, clipdrop, codes, daily, news, pricewatch, quickcard, receipts, ServiceState,
};

fn body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

fn id_param(req: &Request) -> Option<u64> {
    req.param("id").parse().ok()
}

async fn err(stream: &mut TcpStream, status: &str, msg: &str) -> anyhow::Result<()> {
    respond_json(stream, status, &json!({"error": msg})).await
}

async fn jpeg(stream: &mut TcpStream, path: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    match path.and_then(|p| std::fs::read(p).ok()) {
        Some(b) => respond(stream, "200 OK", "image/jpeg", &b).await,
        None => respond(stream, "404 Not Found", "text/plain", b"No picture").await,
    }
}

fn person_json(p: &birthdays::Person, today: chrono::NaiveDate) -> Value {
    let next = birthdays::next_occurrence(p.month, p.day, today);
    json!({
        "id": p.id, "name": p.name, "month": p.month, "day": p.day, "year": p.year, "check_in_days": p.check_in_days,
        "last_contact": p.last_contact,
        "next": next.map(|d| d.format("%Y-%m-%d").to_string()),
        "in_days": next.map(|d| (d - today).num_days()),
        "turning": next.and_then(|d| p.turning(d)),
        "text": birthdays::describe(p, today),
    })
}

fn receipt_json(r: &receipts::Receipt, today: chrono::NaiveDate) -> Value {
    let end = receipts::warranty_end(r);
    json!({
        "id": r.id, "store": r.store, "item": r.item, "price": r.price, "currency": r.currency,
        "purchase_date": r.purchase_date, "warranty_months": r.warranty_months, "has_image": !r.image.is_empty(), "added": r.added,
        "warranty_end": end.map(|d| d.format("%Y-%m-%d").to_string()),
        "days_left": end.map(|d| (d - today).num_days()),
    })
}

fn pw_json(i: &pricewatch::WatchItem) -> Value {
    json!({
        "id": i.id, "url": i.url, "label": i.label, "target_price": i.target_price, "currency": i.currency, "last_price": i.last_price,
        "in_stock": i.in_stock, "last_checked": i.last_checked, "last_error": i.last_error,
    })
}

pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let d = &st.daily;
    let today = chrono::Local::now().date_naive();
    match (req.method.as_str(), req.path.as_str()) {
        // ---- login codes
        ("GET", "/api/daily/code") => respond_json(stream, "200 OK", &codes::status(st)).await?,
        ("POST", "/api/daily/code/extend") => {
            st.bus.send(Command::LoginCodeExtend);
            ok(stream).await?
        }

        // ---- QR drop and clipboard
        ("GET", "/api/drop") => respond_json(stream, "200 OK", &json!({ "drops": d.drops.list(), "clipboard": d.drops.clipboard(), "max": clipdrop::MAX_DROPS })).await?,
        ("POST", "/api/drop") => match body(req).get("text").and_then(Value::as_str) {
            Some(t) => match d.drops.add("web", t) {
                Ok(drop) => respond_json(stream, "200 OK", &json!({"ok": true, "id": drop.id})).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            },
            None => bad_request(stream, "Send {\"text\": \"https://...\"}").await?,
        },
        ("GET", "/api/drop/qr.png") => match id_param(req).and_then(|id| d.drops.get(id)) {
            Some(drop) => match clipdrop::qr_png_bytes(&drop.text) {
                Ok(png) => respond(stream, "200 OK", "image/png", &png).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            },
            None => err(stream, "404 Not Found", "No such drop").await?,
        },
        ("GET", "/api/clipboard/qr.png") => match req.param("index").parse::<usize>().ok().and_then(|i| d.drops.clipboard().get(i).cloned()) {
            Some(text) => match clipdrop::clean_text(&text).and_then(|t| clipdrop::qr_png_bytes(&t)) {
                Ok(png) => respond(stream, "200 OK", "image/png", &png).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            },
            None => err(stream, "404 Not Found", "No such clipboard entry").await?,
        },
        ("POST", "/api/clipboard/send") => match body(req).get("index").and_then(Value::as_u64) {
            Some(i) => match clipdrop::send_back(i as usize) {
                Ok(()) => ok(stream).await?,
                Err(e) => err(stream, "409 Conflict", &e).await?,
            },
            None => bad_request(stream, "Send {\"index\": 0}").await?,
        },

        // ---- voice notes to the PC inbox
        ("GET", "/api/voicenotes") => respond_json(stream, "200 OK", &d.notes.status_json()).await?,
        ("POST", "/api/voicenotes") => {
            let v = body(req);
            let (kind, text) = (v.get("kind").and_then(Value::as_str).unwrap_or("note"), v.get("text").and_then(Value::as_str).unwrap_or(""));
            match d.notes.queue(kind, text, chrono::Local::now()) {
                Ok(name) => {
                    let sent = d.notes.flush_to_link();
                    respond_json(stream, "200 OK", &json!({"ok": true, "file": name, "delivered": sent > 0})).await?
                }
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        // A recorded WAV (16-bit mono PCM) in the body: dead air is cut and the result is kept in notes/audio/.
        ("POST", "/api/voicenotes/trim") => {
            let name = format!("note-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
            match crate::services::voicenotes::save_trimmed_wav(&st.data_dir, &name, &req.body) {
                Ok((before, after, path)) => respond_json(stream, "200 OK", &json!({"ok": true, "seconds_before": before, "seconds_after": after, "file": path.file_name().map(|f| f.to_string_lossy().into_owned())})).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("POST", "/api/voicenotes/flush") => respond_json(stream, "200 OK", &json!({"ok": true, "delivered": d.notes.flush_to_link()})).await?,

        // ---- price watch
        ("GET", "/api/pricewatch") => respond_json(stream, "200 OK", &json!({ "items": d.prices.list().iter().map(pw_json).collect::<Vec<_>>(), "max": pricewatch::MAX_ITEMS })).await?,
        ("POST", "/api/pricewatch") => {
            let v = body(req);
            let url = v.get("url").and_then(Value::as_str).unwrap_or("");
            let label = v.get("label").and_then(Value::as_str).unwrap_or("");
            let target = v.get("target_price").and_then(Value::as_f64).unwrap_or(0.0);
            let cur = v.get("currency").and_then(Value::as_str).unwrap_or("");
            match d.prices.add(url, label, target, cur) {
                Ok(item) => respond_json(stream, "200 OK", &json!({"ok": true, "item": pw_json(&item)})).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("POST", "/api/pricewatch/remove") => match body(req).get("id").and_then(Value::as_u64) {
            Some(id) if d.prices.remove(id) => ok(stream).await?,
            _ => err(stream, "404 Not Found", "No such item").await?,
        },
        ("POST", "/api/pricewatch/check") => match body(req).get("id").and_then(Value::as_u64) {
            Some(id) => {
                let (checked, alerts) = pricewatch::check_and_alert(st, Some(id)).await;
                respond_json(stream, "200 OK", &json!({"ok": checked > 0, "checked": checked, "alerts": alerts, "item": d.prices.get(id).map(|i| pw_json(&i))})).await?
            }
            None => {
                let st2 = st.clone();
                st.rt.spawn(async move {
                    pricewatch::check_and_alert(&st2, None).await;
                });
                respond_json(stream, "200 OK", &json!({"ok": true, "started": true})).await?
            }
        },

        // ---- receipts
        ("GET", "/api/receipts") => respond_json(stream, "200 OK", &json!({ "items": d.receipts.list().iter().map(|r| receipt_json(r, today)).collect::<Vec<_>>() })).await?,
        ("GET", "/api/receipts/image") => jpeg(stream, id_param(req).and_then(|id| d.receipts.image_path(id))).await?,
        ("POST", "/api/receipts/capture") => match receipts::capture(st, None).await {
            Ok(r) => respond_json(stream, "200 OK", &json!({"ok": true, "item": receipt_json(&r, today), "message": receipts::captured_sentence(&r, today)})).await?,
            Err(e) => err(stream, "502 Bad Gateway", &format!("{e:#}")).await?,
        },
        ("POST", "/api/receipts/update") => {
            let v = body(req);
            match v.get("id").and_then(Value::as_u64) {
                Some(id) => match d.receipts.update(id, &v) {
                    Ok(r) => respond_json(stream, "200 OK", &json!({"ok": true, "item": receipt_json(&r, today)})).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                },
                None => bad_request(stream, "Send {\"id\": 1, ...}").await?,
            }
        }
        ("DELETE", "/api/receipts") => match id_param(req).map(|id| d.receipts.remove(id)) {
            Some(Ok(true)) => ok(stream).await?,
            Some(Err(e)) => err(stream, "500 Internal Server Error", &e.to_string()).await?,
            _ => err(stream, "404 Not Found", "No such receipt").await?,
        },

        // ---- guest Wi-Fi
        ("GET", "/api/guestwifi") => {
            let card = daily::guest_card(st);
            respond_json(stream, "200 OK", &json!({
                "configured": card.is_some(),
                "ssid": card.as_ref().map(|c| c.0.ssid.clone()),
                "security": card.as_ref().map(|c| c.0.security.clone()),
                "password": card.as_ref().map(|c| c.0.password.clone()),
            })).await?
        }
        ("GET", "/api/guestwifi/qr.png") => match daily::guest_card(st).and_then(|(_, p)| clipdrop::qr_png_bytes(&p).ok()) {
            Some(png) => respond(stream, "200 OK", "image/png", &png).await?,
            None => err(stream, "404 Not Found", "Guest Wi-Fi is not set up").await?,
        },
        ("POST", "/api/guestwifi/show") => {
            st.bus.send(Command::ShowGuestWifi);
            ok(stream).await?
        }

        // ---- birthdays
        ("GET", "/api/birthdays") => {
            let mut people: Vec<Value> = d.birthdays.list().iter().map(|p| person_json(p, today)).collect();
            people.sort_by_key(|p| p["in_days"].as_i64().unwrap_or(i64::MAX));
            respond_json(stream, "200 OK", &json!({ "people": people })).await?
        }
        ("POST", "/api/birthdays") => {
            let v = body(req);
            let name = v.get("name").and_then(Value::as_str).unwrap_or("");
            let (m, day) = (v.get("month").and_then(Value::as_u64), v.get("day").and_then(Value::as_u64));
            match (m, day) {
                (Some(m), Some(day)) => match d.birthdays.add(name, m as u32, day as u32, v.get("year").and_then(Value::as_i64).map(|y| y as i32), v.get("check_in_days").and_then(Value::as_u64).unwrap_or(0) as u32, today) {
                    Ok(p) => respond_json(stream, "200 OK", &json!({"ok": true, "person": person_json(&p, today)})).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                },
                _ => bad_request(stream, "Send {\"name\": \"Anna\", \"month\": 3, \"day\": 14}").await?,
            }
        }
        ("POST", "/api/birthdays/update") => {
            let v = body(req);
            match v.get("id").and_then(Value::as_u64) {
                Some(id) => match d.birthdays.update(id, &v, today) {
                    Ok(p) => respond_json(stream, "200 OK", &json!({"ok": true, "person": person_json(&p, today)})).await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                },
                None => bad_request(stream, "Send {\"id\": 1, ...}").await?,
            }
        }
        ("POST", "/api/birthdays/contact") => match body(req).get("id").and_then(Value::as_u64).map(|id| d.birthdays.log_contact(id, today)) {
            Some(Ok(p)) => respond_json(stream, "200 OK", &json!({"ok": true, "person": person_json(&p, today)})).await?,
            Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
            None => bad_request(stream, "Send {\"id\": 1}").await?,
        },
        ("DELETE", "/api/birthdays") => match id_param(req).map(|id| d.birthdays.remove(id)) {
            Some(Ok(true)) => ok(stream).await?,
            _ => err(stream, "404 Not Found", "No such person").await?,
        },

        // ---- call sign
        ("GET", "/api/callsign") => respond_json(stream, "200 OK", &d.call.status_json()).await?,
        ("POST", "/api/callsign") => match body(req).get("on").and_then(Value::as_bool) {
            Some(on) => {
                st.bus.send(Command::SetInCall(on));
                // The sign is switched by the call-sign task; answer with what was asked.
                let mut s = d.call.status_json();
                s["on"] = json!(on);
                respond_json(stream, "200 OK", &s).await?
            }
            None => bad_request(stream, "Send {\"on\": true|false}").await?,
        },
        ("POST", "/api/callsign/record") => {
            st.bus.send(Command::RecordMeetingFromCall);
            ok(stream).await?
        }

        // ---- where is it
        ("GET", "/api/whereis") => respond_json(stream, "200 OK", &json!({ "items": d.places.list().iter().map(|p| json!({"id": p.id, "item": p.item, "place": p.place, "time": p.time, "has_photo": !p.photo.is_empty()})).collect::<Vec<_>>() })).await?,
        ("POST", "/api/whereis") => {
            let v = body(req);
            let photo = if v.get("photo").and_then(Value::as_bool).unwrap_or(false) { st.vision.live_frame() } else { None };
            match d.places.remember(v.get("item").and_then(Value::as_str).unwrap_or(""), v.get("place").and_then(Value::as_str).unwrap_or(""), photo.as_deref(), chrono::Local::now()) {
                Ok(p) => respond_json(stream, "200 OK", &json!({"ok": true, "id": p.id})).await?,
                Err(e) => bad_request(stream, &e.to_string()).await?,
            }
        }
        ("GET", "/api/whereis/photo") => jpeg(stream, id_param(req).and_then(|id| d.places.photo_path(id))).await?,
        ("DELETE", "/api/whereis") => match id_param(req).map(|id| d.places.forget(id)) {
            Some(Ok(true)) => ok(stream).await?,
            _ => err(stream, "404 Not Found", "No such entry").await?,
        },

        // ---- quick card
        ("GET", "/api/quick") => match quickcard::evaluate(req.param("q"), chrono::Utc::now()) {
            Ok(card) => respond_json(stream, "200 OK", &json!({"title": card.title, "lines": card.lines})).await?,
            Err(e) => bad_request(stream, &e.to_string()).await?,
        },
        ("POST", "/api/quick") => match body(req).get("q").and_then(Value::as_str).map(|q| quickcard::evaluate(q, chrono::Utc::now())) {
            Some(Ok(card)) => {
                st.bus.emit(Event::QuickCard { title: card.title.clone(), lines: card.lines.clone() });
                respond_json(stream, "200 OK", &json!({"title": card.title, "lines": card.lines})).await?
            }
            Some(Err(e)) => bad_request(stream, &e.to_string()).await?,
            None => bad_request(stream, "Send {\"q\": \"15% of 80\"}").await?,
        },

        // ---- news
        ("GET", "/api/news") => respond_json(stream, "200 OK", &d.news.preview(&st.config.section::<news::NewsConfig>("news"))).await?,
        ("POST", "/api/news/refresh") => {
            let topics: Vec<String> = body(req).get("topics").and_then(Value::as_array).map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            match d.news.digest(st, &topics, true).await {
                Ok((text, by_model)) => respond_json(stream, "200 OK", &json!({"ok": true, "digest": text, "written_by_claude": by_model})).await?,
                Err(e) => err(stream, "502 Bad Gateway", &e.to_string()).await?,
            }
        }

        // ---- sunrise and gentle alarm, softer night voice
        ("GET", "/api/alarm-wake") => {
            let alarms: Vec<Value> = st.timers.list_all().1.iter().map(|a| json!({"id": a.id, "time": format!("{:02}:{:02}", a.hour, a.minute), "label": a.label, "enabled": a.enabled, "sunrise_minutes": a.sunrise_minutes, "gentle_ramp": a.gentle_ramp})).collect();
            respond_json(stream, "200 OK", &json!({ "alarms": alarms, "ramp_secs": crate::services::timers::RAMP_SECS })).await?
        }
        ("POST", "/api/alarm-wake") => {
            let v = body(req);
            match v.get("id").and_then(Value::as_u64) {
                Some(id) => match st.timers.set_alarm_wake(id, v.get("sunrise_minutes").and_then(Value::as_u64).map(|m| m as u32), v.get("gentle_ramp").and_then(Value::as_bool)) {
                    Ok(true) => ok(stream).await?,
                    Ok(false) => err(stream, "404 Not Found", "No such alarm").await?,
                    Err(e) => bad_request(stream, &e.to_string()).await?,
                },
                None => bad_request(stream, "Send {\"id\": 1, \"sunrise_minutes\": 10, \"gentle_ramp\": true}").await?,
            }
        }
        ("GET", "/api/voice-night") => respond_json(stream, "200 OK", &crate::voice::tts::night_status_json(&st.config, st.settings.snapshot().night_mode)).await?,

        _ => return crate::services::web_health::route(req, stream, st).await,
    }
    Ok(true)
}
