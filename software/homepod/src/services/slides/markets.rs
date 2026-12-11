//! Markets slide: watchlist, Yahoo chart and Frankfurter FX parsing.

use super::*;

pub const DEFAULT_WATCHLIST: [&str; 6] = ["NVDA", "AAPL", "GOOGL", "MSFT", "AMZN", "BTC-USD"];
pub const WATCHLIST_MAX: usize = 12;
pub(super) const SPARK_POINTS: usize = 32;

/// `[markets]` in config.toml.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MarketsConfig {
    /// FX pairs "BASE/QUOTE" (ECB reference rates via frankfurter.app).
    pub fx: Vec<String>,
    /// Minutes between refreshes while the slide is being looked at.
    pub refresh_minutes: u64,
}

impl Default for MarketsConfig {
    fn default() -> Self {
        Self {
            fx: vec!["EUR/USD".into(), "EUR/CZK".into()],
            refresh_minutes: 5,
        }
    }
}

/// One FX pair or ticker with its last known quote.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct QuoteRow {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    /// Change against the previous close / previous day, in percent.
    pub change_pct: f64,
    pub currency: String,
    /// Recent closes for the sparkline (oldest first).
    pub spark: Vec<f32>,
    /// Unix seconds of this quote (0 = never fetched).
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MarketSnapshot {
    pub fx: Vec<QuoteRow>,
    pub stocks: Vec<QuoteRow>,
    /// Unix seconds of the last successful refresh (0 = never).
    pub updated: i64,
    /// The last refresh failed: values are older.
    pub stale: bool,
}

/// Upper-case ticker if it looks like one: 1..=12 of `A-Z 0-9 . - ^ =`, starting with a letter,
/// digit or `^`, not ending in `.` or `-`.
pub fn normalize_ticker(raw: &str) -> Option<String> {
    let t = raw.trim().to_ascii_uppercase();
    let first = t.chars().next()?;
    let ok = (1..=12).contains(&t.len())
        && (first.is_ascii_alphanumeric() || first == '^')
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '^' | '='))
        && !t.ends_with(['.', '-']);
    ok.then_some(t)
}

/// Thin a series to at most `SPARK_POINTS` values (keeps the last one).
pub(super) fn thin(values: &[f64]) -> Vec<f32> {
    if values.len() <= SPARK_POINTS {
        return values.iter().map(|v| *v as f32).collect();
    }
    let step = (values.len() - 1) as f64 / (SPARK_POINTS - 1) as f64;
    (0..SPARK_POINTS)
        .map(|i| values[((i as f64 * step).round() as usize).min(values.len() - 1)] as f32)
        .collect()
}

/// Yahoo Finance `v8/finance/chart/<SYMBOL>?range=1d&interval=15m` answer -> quote.
pub fn parse_yahoo_chart(json: &str) -> Result<QuoteRow> {
    let v: Value = serde_json::from_str(json).context("quote answer is not JSON")?;
    let chart = &v["chart"];
    if let Some(desc) = chart["error"]["description"].as_str() {
        bail!("{desc}");
    }
    let r = chart["result"].get(0).context("no quote in the answer")?;
    let meta = &r["meta"];
    let symbol = meta["symbol"].as_str().unwrap_or("").to_owned();
    let closes: Vec<f64> = r["indicators"]["quote"][0]["close"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .filter(|x| x.is_finite() && *x > 0.0)
                .collect()
        })
        .unwrap_or_default();
    let price = meta["regularMarketPrice"]
        .as_f64()
        .or_else(|| closes.last().copied())
        .context("no price")?;
    if !price.is_finite() || price <= 0.0 {
        bail!("no usable price");
    }
    let prev = meta["previousClose"]
        .as_f64()
        .or_else(|| meta["chartPreviousClose"].as_f64())
        .filter(|p| *p > 0.0);
    let change_pct = prev.map(|p| (price - p) / p * 100.0).unwrap_or(0.0);
    let name = meta["shortName"]
        .as_str()
        .or_else(|| meta["longName"].as_str())
        .unwrap_or(&symbol)
        .trim()
        .to_owned();
    let mut series = closes;
    if series.is_empty() {
        series.push(price);
    }
    Ok(QuoteRow {
        symbol,
        name,
        price,
        change_pct,
        currency: meta["currency"].as_str().unwrap_or("").to_owned(),
        spark: thin(&series),
        at: meta["regularMarketTime"].as_i64().unwrap_or(0),
    })
}

/// Split "EUR/USD" into ("EUR", "USD").
pub fn parse_pair(pair: &str) -> Option<(String, String)> {
    let (a, b) = pair.trim().split_once(['/', '-'])?;
    let ok = |s: &str| s.len() == 3 && s.chars().all(|c| c.is_ascii_alphabetic());
    (ok(a) && ok(b) && !a.eq_ignore_ascii_case(b))
        .then(|| (a.to_ascii_uppercase(), b.to_ascii_uppercase()))
}

/// frankfurter.app time series (`/<start>..?from=EUR&to=USD,CZK`) -> one row per target currency.
/// Price = last day, change = against the day before, sparkline = every day in the answer.
pub fn parse_frankfurter_series(json: &str) -> Result<Vec<QuoteRow>> {
    let v: Value = serde_json::from_str(json).context("FX answer is not JSON")?;
    let base = v["base"]
        .as_str()
        .context("FX answer has no base")?
        .to_owned();
    let rates = v["rates"].as_object().context("FX answer has no rates")?;
    let mut days: Vec<(&String, &Value)> = rates.iter().collect();
    days.sort_by(|a, b| a.0.cmp(b.0));
    let mut series: std::collections::BTreeMap<String, Vec<f64>> = Default::default();
    for (_, day) in &days {
        if let Some(obj) = day.as_object() {
            for (cur, rate) in obj {
                if let Some(r) = rate.as_f64().filter(|r| *r > 0.0) {
                    series.entry(cur.clone()).or_default().push(r);
                }
            }
        }
    }
    let last_day = days
        .last()
        .and_then(|(d, _)| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let at = last_day
        .and_then(|d| d.and_hms_opt(16, 0, 0))
        .and_then(|dt| Local.from_local_datetime(&dt).earliest())
        .map(|t| t.timestamp())
        .unwrap_or(0);
    let rows: Vec<QuoteRow> = series
        .into_iter()
        .filter(|(_, s)| !s.is_empty())
        .map(|(cur, s)| {
            let price = *s.last().unwrap_or(&0.0);
            let change_pct = if s.len() >= 2 {
                (price - s[s.len() - 2]) / s[s.len() - 2] * 100.0
            } else {
                0.0
            };
            QuoteRow {
                symbol: format!("{base}/{cur}"),
                name: format!("{base} in {cur}"),
                price,
                change_pct,
                currency: cur,
                spark: thin(&s),
                at,
            }
        })
        .collect();
    if rows.is_empty() {
        bail!("FX answer has no rates");
    }
    Ok(rows)
}

pub(super) fn load_watchlist(path: &Path) -> Vec<String> {
    let list: Option<Vec<String>> = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    match list {
        Some(l) => l
            .iter()
            .filter_map(|t| normalize_ticker(t))
            .take(WATCHLIST_MAX)
            .collect(),
        None => DEFAULT_WATCHLIST.iter().map(|s| s.to_string()).collect(),
    }
}

#[derive(Default)]
pub(super) struct MarketState {
    pub(super) last_shown: Option<Instant>,
    pub(super) last_fetch: Option<Instant>,
    pub(super) updated: i64,
    pub(super) stale: bool,
    /// Symbols that already raised a price alert today.
    pub(super) alerted: HashMap<String, NaiveDate>,
}
