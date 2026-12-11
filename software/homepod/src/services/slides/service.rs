//! The slides service: refreshes the feed, markets and deck and answers their commands.

use super::*;

/// How long after the markets slide was last shown quotes keep refreshing.
pub(super) const MARKETS_WATCH_FOR: Duration = Duration::from_secs(10 * 60);
/// Day move that raises a price alert (once per symbol and day).
pub(super) const PRICE_ALERT_PCT: f64 = 5.0;
/// `Command::SlideShown` value for the Markets tool (not a carousel slide: those are 0..=5).
pub const SLIDE_MARKETS: u32 = 100;

pub struct SlidesService {
    bus: Bus,
    data_dir: PathBuf,
    feed: Mutex<NotificationFeed>,
    deck: Mutex<Vec<DeckTile>>,
    watchlist: Mutex<Vec<String>>,
    quotes: Mutex<HashMap<String, QuoteRow>>,
    market: Mutex<MarketState>,
    wake: tokio::sync::Notify,
    package_status: Mutex<Option<HashMap<u64, PackageStatus>>>,
    pub desktop: DesktopConfig,
    pub markets_cfg: MarketsConfig,
}

impl SlidesService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: &Path) -> Self {
        let state = data_dir.join("state");
        let deck = std::fs::read_to_string(state.join("deck.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<DeckTile>>(&s).ok())
            .and_then(|d| validate_deck(d).ok())
            .unwrap_or_else(default_deck);
        let quotes: HashMap<String, QuoteRow> = std::fs::read_to_string(state.join("quotes.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<QuoteRow>>(&s).ok())
            .map(|v| v.into_iter().map(|q| (q.symbol.clone(), q)).collect())
            .unwrap_or_default();
        let updated = quotes.values().map(|q| q.at).max().unwrap_or(0);
        Self {
            bus,
            data_dir: data_dir.to_path_buf(),
            feed: Mutex::new(NotificationFeed::load(state.join("notifications.json"))),
            deck: Mutex::new(deck),
            watchlist: Mutex::new(load_watchlist(&state.join("watchlist.json"))),
            quotes: Mutex::new(quotes),
            market: Mutex::new(MarketState {
                updated,
                stale: updated > 0,
                ..Default::default()
            }),
            wake: tokio::sync::Notify::new(),
            package_status: Mutex::new(None),
            desktop: config.section("desktop"),
            markets_cfg: config.section("markets"),
        }
    }

    fn state_path(&self, name: &str) -> PathBuf {
        self.data_dir.join("state").join(name)
    }

    pub fn cheat_dir(&self) -> PathBuf {
        cheat_dir(&self.data_dir)
    }

    // ---- feed

    pub fn notifications(&self) -> Vec<FeedItem> {
        self.feed.lock().unwrap().items().to_vec()
    }

    pub fn notify(&self, kind: &str, title: &str, text: &str) {
        let added = self
            .feed
            .lock()
            .unwrap()
            .push(kind, title, text, Local::now())
            .is_some();
        if added {
            self.emit_feed();
        }
    }

    pub fn clear_notifications(&self) {
        self.feed.lock().unwrap().clear();
        self.emit_feed();
    }

    pub fn remove_notification(&self, id: u64) -> bool {
        let removed = self.feed.lock().unwrap().remove(id);
        if removed {
            self.emit_feed();
        }
        removed
    }

    fn emit_feed(&self) {
        self.bus
            .emit(Event::NotificationsUpdated(self.notifications()));
    }

    fn on_packages(&self, items: &[PackageItem]) {
        let mut guard = self.package_status.lock().unwrap();
        let first = guard.is_none();
        let known = guard.get_or_insert_with(HashMap::new);
        let mut changes = Vec::new();
        for item in items {
            let prev = known.insert(item.id, item.status);
            if !first {
                if let Some(change) = package_change(prev, item) {
                    changes.push(change);
                }
            }
        }
        drop(guard);
        for (title, text) in changes {
            self.notify("package", &title, &text);
        }
    }

    // ---- cheat sheets

    pub fn emit_cheatsheets(&self) {
        self.bus.emit(Event::CheatsheetsUpdated(list_cheatsheets(
            &self.cheat_dir(),
        )));
    }

    // ---- deck

    pub fn deck(&self) -> Vec<DeckTile> {
        self.deck.lock().unwrap().clone()
    }

    pub fn set_deck(&self, tiles: Vec<DeckTile>) -> Result<Vec<DeckTile>> {
        let tiles = validate_deck(tiles)?;
        write_json_atomic(&self.state_path("deck.json"), &tiles)?;
        *self.deck.lock().unwrap() = tiles.clone();
        self.bus.emit(Event::DeckUpdated(tiles.clone()));
        Ok(tiles)
    }

    /// Run a tapped tile. Returns the toast text.
    pub fn run_tile(&self, tile_id: &str) -> String {
        let Some(t) = self.deck().into_iter().find(|t| t.id == tile_id) else {
            return "That tile is gone".into();
        };
        // Every PC tile goes through `Command::PcMacro` / `PcRestart`, which the link refuses while the privacy
        // lock is closed (macros area; only the PC screen lock is exempt). Say so here instead of "sent".
        let locked = !crate::services::lock::allowed(crate::services::lock::Area::Macros);
        let pc = |id: &str| {
            if locked && crate::services::link::macro_needs_unlock(id) {
                return format!("{}: the privacy lock is closed", t.label);
            }
            self.bus.send(Command::PcMacro { id: id.into() });
            format!("{}: sent to the PC", t.label)
        };
        match &t.action {
            TileAction::Wol => match send_wol(&self.desktop) {
                Ok(()) => "Wake-on-LAN sent".into(),
                Err(e) => {
                    tracing::warn!("deck: {e:#}");
                    format!("{e}")
                }
            },
            TileAction::RestartPc if locked => {
                "Restart not sent: the privacy lock is closed".into()
            }
            TileAction::RestartPc => {
                self.bus.send(Command::PcRestart);
                "Restart sent to the PC".into()
            }
            TileAction::Macro { id } => pc(id),
            TileAction::ScreenshotQr => pc("screenshot_to_qr"),
            TileAction::AudioSwitch => pc("audio_switch"),
            TileAction::LockPc => pc("lock"),
        }
    }

    // ---- markets

    pub fn watchlist(&self) -> Vec<String> {
        self.watchlist.lock().unwrap().clone()
    }

    fn save_watchlist(&self, list: &[String]) -> Result<()> {
        write_json_atomic(&self.state_path("watchlist.json"), list)
    }

    pub fn watch_add(&self, raw: &str) -> Result<Vec<String>> {
        let Some(t) = normalize_ticker(raw) else {
            bail!("\"{}\" is not a ticker", raw.trim())
        };
        let list = {
            let mut list = self.watchlist.lock().unwrap();
            if list.contains(&t) {
                return Ok(list.clone());
            }
            if list.len() >= WATCHLIST_MAX {
                bail!("The watchlist holds {WATCHLIST_MAX} tickers");
            }
            list.push(t);
            list.clone()
        };
        self.save_watchlist(&list)?;
        self.emit_markets();
        self.wake.notify_one();
        Ok(list)
    }

    pub fn watch_remove(&self, raw: &str) -> Result<bool> {
        let t = normalize_ticker(raw).unwrap_or_default();
        let list = {
            let mut list = self.watchlist.lock().unwrap();
            let before = list.len();
            list.retain(|s| *s != t);
            if list.len() == before {
                return Ok(false);
            }
            list.clone()
        };
        self.save_watchlist(&list)?;
        self.emit_markets();
        Ok(true)
    }

    fn fx_pairs(&self) -> Vec<(String, String)> {
        self.markets_cfg
            .fx
            .iter()
            .filter_map(|p| parse_pair(p))
            .collect()
    }

    pub fn market_snapshot(&self) -> MarketSnapshot {
        let quotes = self.quotes.lock().unwrap();
        let m = self.market.lock().unwrap();
        let row = |sym: &str| {
            quotes.get(sym).cloned().unwrap_or_else(|| QuoteRow {
                symbol: sym.into(),
                ..Default::default()
            })
        };
        MarketSnapshot {
            fx: self
                .fx_pairs()
                .iter()
                .map(|(a, b)| row(&format!("{a}/{b}")))
                .collect(),
            stocks: self.watchlist().iter().map(|s| row(s)).collect(),
            updated: m.updated,
            stale: m.stale,
        }
    }

    pub fn emit_markets(&self) {
        self.bus.emit(Event::MarketsUpdated(self.market_snapshot()));
    }

    fn slide_shown(&self, index: u32) {
        if index != SLIDE_MARKETS {
            return;
        }
        let due = {
            let mut m = self.market.lock().unwrap();
            m.last_shown = Some(Instant::now());
            m.last_fetch
                .is_none_or(|t| t.elapsed() >= self.refresh_every())
        };
        if due {
            self.wake.notify_one();
        }
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.markets_cfg.refresh_minutes.clamp(1, 120) * 60)
    }

    /// Fetch FX and every ticker. Keeps old values of anything that fails.
    async fn refresh_markets(&self, http: &reqwest::Client) {
        let mut fresh: Vec<QuoteRow> = Vec::new();
        let mut failures = 0usize;
        // FX: one request per base currency.
        let mut by_base: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for (a, b) in self.fx_pairs() {
            by_base.entry(a).or_default().push(b);
        }
        let start = (Local::now().date_naive() - chrono::Duration::days(21)).format("%Y-%m-%d");
        for (base, targets) in by_base {
            let url = format!(
                "https://api.frankfurter.app/{start}..?from={base}&to={}",
                targets.join(",")
            );
            match fetch_text(http, &url)
                .await
                .and_then(|t| parse_frankfurter_series(&t))
            {
                Ok(rows) => fresh.extend(rows),
                Err(e) => {
                    failures += 1;
                    tracing::warn!("markets: FX {base}: {e:#}");
                }
            }
        }
        for sym in self.watchlist() {
            let url = format!(
                "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=15m",
                url::form_urlencoded::byte_serialize(sym.as_bytes()).collect::<String>()
            );
            match fetch_text(http, &url)
                .await
                .and_then(|t| parse_yahoo_chart(&t))
            {
                Ok(mut q) => {
                    q.symbol = sym.clone();
                    fresh.push(q);
                }
                Err(e) => {
                    failures += 1;
                    tracing::warn!("markets: {sym}: {e:#}");
                }
            }
        }
        let now = Local::now();
        let mut alerts = Vec::new();
        {
            let mut quotes = self.quotes.lock().unwrap();
            let mut m = self.market.lock().unwrap();
            for q in &fresh {
                if q.change_pct.abs() >= PRICE_ALERT_PCT
                    && !q.symbol.contains('/')
                    && m.alerted.get(&q.symbol) != Some(&now.date_naive())
                {
                    m.alerted.insert(q.symbol.clone(), now.date_naive());
                    let dir = if q.change_pct > 0.0 { "up" } else { "down" };
                    alerts.push((
                        q.symbol.clone(),
                        format!(
                            "{dir} {:.1}% today at {:.2} {}",
                            q.change_pct.abs(),
                            q.price,
                            q.currency
                        ),
                    ));
                }
                let mut q = q.clone();
                if q.at == 0 {
                    q.at = now.timestamp();
                }
                quotes.insert(q.symbol.clone(), q);
            }
            m.last_fetch = Some(Instant::now());
            if !fresh.is_empty() {
                m.updated = now.timestamp();
            }
            m.stale = failures > 0;
            let all: Vec<QuoteRow> = quotes.values().cloned().collect();
            if let Err(e) = write_json_atomic(&self.state_path("quotes.json"), &all) {
                tracing::warn!("markets: cache save failed: {e:#}");
            }
        }
        for (sym, text) in alerts {
            self.notify("price", &sym, &text);
        }
        self.emit_markets();
    }

    pub fn emit(&self) {
        self.emit_feed();
        self.emit_cheatsheets();
        self.bus.emit(Event::DeckUpdated(self.deck()));
        self.emit_markets();
    }
}

pub(super) async fn fetch_text(http: &reqwest::Client, url: &str) -> Result<String> {
    let resp = http.get(url).send().await.context("request failed")?;
    let status = resp.status();
    let text = resp.text().await.context("read answer")?;
    if !status.is_success() && !text.trim_start().starts_with('{') {
        bail!("HTTP {status}");
    }
    Ok(text)
}

/// Seed the cheat sheets, listen for feed sources and slide commands, refresh quotes while watched.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let svc = st.slides.clone();
    match seed_starter_sheets(&svc.cheat_dir()) {
        Ok(true) => tracing::info!("cheat sheets: wrote the starter sheets"),
        Ok(false) => {}
        Err(e) => tracing::warn!("cheat sheets: {e:#}"),
    }

    // Feed sources
    {
        let svc = svc.clone();
        let mut rx = st.bus.subscribe();
        rt.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match rx.recv().await {
                    Ok(Event::UrgentAlert { title, body }) => svc.notify("urgent", &title, &body),
                    Ok(Event::Ringing(Some(Ringing::Reminder { text, .. }))) => {
                        svc.notify("reminder", "Reminder", &text)
                    }
                    Ok(Event::PackagesUpdated(items)) => svc.on_packages(&items),
                    Ok(Event::Notification { kind, title, text }) => {
                        svc.notify(&kind, &title, &text)
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    // Slide commands
    {
        let svc = svc.clone();
        let mut rx = st.bus.subscribe_commands();
        rt.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match rx.recv().await {
                    Ok(Command::DeckAction { tile_id }) => {
                        let svc = svc.clone();
                        // Wake-on-LAN does blocking socket work.
                        let toast = tokio::task::spawn_blocking(move || svc.run_tile(&tile_id))
                            .await
                            .unwrap_or_default();
                        if !toast.is_empty() {
                            st.bus.emit(Event::Toast(toast));
                        }
                    }
                    Ok(Command::NotificationsClear) => svc.clear_notifications(),
                    Ok(Command::OpenCheatsheet(name)) => {
                        let dir = svc.cheat_dir();
                        let view =
                            tokio::task::spawn_blocking(move || read_cheatsheet(&dir, &name))
                                .await
                                .unwrap_or_default();
                        st.bus.emit(Event::CheatsheetOpened(view));
                    }
                    Ok(Command::WatchlistAdd(t)) => {
                        if let Err(e) = svc.watch_add(&t) {
                            st.bus.emit(Event::Toast(e.to_string()));
                        }
                    }
                    Ok(Command::WatchlistRemove(t)) => {
                        if let Err(e) = svc.watch_remove(&t) {
                            st.bus.emit(Event::Toast(e.to_string()));
                        }
                    }
                    Ok(Command::SlideShown(i)) => svc.slide_shown(i),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    // Quotes: only while the markets slide was shown in the last 10 minutes.
    rt.spawn(async move {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Mozilla/5.0 (X11; Linux aarch64) dexa-homepod/0.1")
            .build()
            .unwrap_or_default();
        loop {
            tokio::select! {
                _ = svc.wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(30)) => {}
            }
            let due = {
                let m = svc.market.lock().unwrap();
                let watched = m
                    .last_shown
                    .is_some_and(|t| t.elapsed() < MARKETS_WATCH_FOR);
                let old = !crate::services::power_save::frozen()
                    && m.last_fetch.is_none_or(|t| {
                        t.elapsed() >= crate::services::power_save::poll_delay(svc.refresh_every())
                    });
                watched && old
            };
            // A ticker added on screen or in the panel is fetched right away.
            let missing = svc
                .watchlist()
                .iter()
                .any(|s| !svc.quotes.lock().unwrap().contains_key(s));
            let watched = svc
                .market
                .lock()
                .unwrap()
                .last_shown
                .is_some_and(|t| t.elapsed() < MARKETS_WATCH_FOR);
            if due || (missing && watched) {
                svc.refresh_markets(&http).await;
            }
        }
    });
}
