//! Real prices over time for the AI (stocks, crypto, indices, currencies, commodities), so a chart or an answer
//! about a price uses numbers from a market source instead of a guess. Yahoo Finance's public chart data first;
//! CoinGecko for a coin Yahoo didn't give. Only the symbol leaves the PC. Blocks: run on the tool loop's worker.
use pixo_core::{http, time};
use serde_json::Value;

/// The most points handed to the model (more would only cost tokens; a chart reads fine with this many).
const POINTS: usize = 48;

/// (Yahoo range, interval, seconds kept from the end; 0 = all)
fn span(range: &str) -> (&'static str, &'static str, i64, u32) {
    match range.trim().to_lowercase().as_str() {
        "1h" | "60m" | "hour" => ("1d", "1m", 3600, 1),
        "4h" => ("1d", "2m", 4 * 3600, 1),
        "5d" | "7d" | "1w" | "week" => ("5d", "30m", 0, 7),
        "1mo" | "30d" | "month" => ("1mo", "1d", 0, 30),
        "3mo" | "90d" => ("3mo", "1d", 0, 90),
        "6mo" => ("6mo", "1d", 0, 180),
        "1y" | "12mo" | "year" => ("1y", "1wk", 0, 365),
        "5y" => ("5y", "1mo", 0, 1825),
        _ => ("1d", "5m", 0, 1),
    }
}

fn plain(symbol: &str) -> bool {
    !symbol.is_empty() && symbol.len() <= 24 && symbol.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '^' | '=' | '.' | '-'))
}

/// `kind`: "crypto" or "stock" (stocks, ETFs, indices like ^GSPC, currencies like EURUSD=X, futures like GC=F).
pub(super) fn history(symbol: &str, kind: &str, range: &str) -> String {
    let symbol = symbol.trim().to_uppercase();
    if !plain(&symbol) {
        return "Error: give a ticker symbol, like AAPL, BTC, SOL, ^GSPC or EURUSD=X.".into();
    }
    let crypto = kind.eq_ignore_ascii_case("crypto");
    let ticker = if crypto && !symbol.contains('-') { format!("{symbol}-USD") } else { symbol.clone() };
    let (yahoo_range, interval, keep, days) = span(range);
    let label = if range.trim().is_empty() { "1d".to_string() } else { range.trim().to_lowercase() };
    match yahoo(&ticker, yahoo_range, interval) {
        Ok((name, currency, points)) => report(&name, &currency, &label, "Yahoo Finance", trim(points, keep)),
        Err(e) if crypto => match coingecko(&symbol, days) {
            Ok((name, points)) => report(&name, "USD", &label, "CoinGecko", trim(points, keep)),
            Err(e2) => format!("Error: no prices for {symbol} ({e}; {e2})."),
        },
        Err(e) => format!("Error: no prices for {ticker} ({e}). Check the symbol (crypto: kind crypto)."),
    }
}

type Points = Vec<(i64, f64)>;

fn get(url: &str) -> Result<Value, String> {
    let res = http::send(&http::Request::get(url).header("User-Agent", "Mozilla/5.0").header("Accept", "application/json").timeout(12_000))?;
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    res.json()
}

fn yahoo(ticker: &str, range: &str, interval: &str) -> Result<(String, String, Points), String> {
    let v = get(&format!("https://query1.finance.yahoo.com/v8/finance/chart/{}?range={range}&interval={interval}", http::url_encode(ticker)))?;
    let r = &v["chart"]["result"][0];
    let meta = &r["meta"];
    let times = r["timestamp"].as_array().ok_or("no data")?;
    let closes = r["indicators"]["quote"][0]["close"].as_array().ok_or("no data")?;
    let points: Points = times.iter().zip(closes).filter_map(|(t, c)| Some((t.as_i64()?, c.as_f64().filter(|x| x.is_finite())?))).collect();
    if points.is_empty() {
        return Err("no data".into());
    }
    let name = meta["longName"].as_str().or(meta["shortName"].as_str()).unwrap_or(ticker);
    Ok((format!("{ticker} ({name})"), meta["currency"].as_str().unwrap_or("").to_owned(), points))
}

fn coingecko(symbol: &str, days: u32) -> Result<(String, Points), String> {
    let found = get(&format!("https://api.coingecko.com/api/v3/search?query={}", http::url_encode(symbol)))?;
    let coins = found["coins"].as_array().ok_or("no coin")?;
    let coin = coins.iter().find(|c| c["symbol"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(symbol))).or(coins.first()).ok_or("no coin")?;
    let id = coin["id"].as_str().ok_or("no coin")?;
    let v = get(&format!("https://api.coingecko.com/api/v3/coins/{}/market_chart?vs_currency=usd&days={days}", http::url_encode(id)))?;
    let points: Points = v["prices"].as_array().ok_or("no data")?.iter().filter_map(|p| Some((p[0].as_f64()? as i64 / 1000, p[1].as_f64().filter(|x| x.is_finite())?))).collect();
    if points.is_empty() {
        return Err("no data".into());
    }
    Ok((format!("{} ({})", symbol, coin["name"].as_str().unwrap_or(id)), points))
}

/// Only the last `keep` seconds (0: all).
fn trim(points: Points, keep: i64) -> Points {
    let Some(&(last, _)) = points.last() else { return points };
    if keep == 0 {
        return points;
    }
    points.into_iter().filter(|(t, _)| *t >= last - keep).collect()
}

/// At most `POINTS`, evenly picked, the first and the latest always kept.
fn thin(points: &[(i64, f64)]) -> Vec<(i64, f64)> {
    if points.len() <= POINTS {
        return points.to_vec();
    }
    (0..POINTS).map(|k| points[k * (points.len() - 1) / (POINTS - 1)]).collect()
}

fn when(t: i64, long: bool) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let l = time::local_from_unix(t);
    if long {
        format!("{} {}", MONTHS[(l.month as usize).clamp(1, 12) - 1], l.day)
    } else {
        format!("{:02}:{:02}", l.hour, l.minute)
    }
}

fn price(v: f64) -> String {
    if v.abs() >= 1000. {
        format!("{v:.2}")
    } else if v.abs() >= 1. {
        format!("{v:.3}")
    } else {
        format!("{v:.6}")
    }
}

fn report(name: &str, currency: &str, range: &str, source: &str, points: Points) -> String {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return "Error: no prices in that range.".into() };
    let long = last.0 - first.0 > 2 * 86_400;
    let (lo, hi) = points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
    let change = last.1 - first.1;
    let pct = if first.1 != 0. { change / first.1 * 100. } else { 0. };
    let mut out = format!(
        "{name}, {currency}, range {range}, from {source} (times are the user's local time).\nLatest {} at {} · change {}{} ({:+.2}%) · low {} · high {}\ntime,price\n",
        price(last.1), when(last.0, long), if change >= 0. { "+" } else { "" }, price(change), pct, price(lo), price(hi)
    );
    for (t, v) in thin(&points) {
        out.push_str(&format!("{},{}\n", when(t, long), price(v)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_ranges_and_thinning() {
        assert!(plain("AAPL") && plain("^GSPC") && plain("EURUSD=X") && plain("BTC-USD") && !plain("a b") && !plain("x&y=1") && !plain(""));
        assert_eq!(span("1h").2, 3600);
        assert_eq!(span("weird").0, "1d");
        let pts: Points = (0..200).map(|i| (i * 60, i as f64)).collect();
        let thinned = thin(&pts);
        assert_eq!((thinned.len(), thinned[0].1, thinned[POINTS - 1].1), (POINTS, 0., 199.));
        assert_eq!(trim(pts, 600).len(), 11);
        let r = report("SOL-USD (Solana)", "USD", "1h", "Yahoo Finance", vec![(0, 100.), (60, 110.)]);
        assert!(r.contains("change +10.000 (+10.00%)") && r.contains("time,price") && r.lines().count() == 5, "{r}");
    }

    #[test]
    #[ignore = "asks Yahoo Finance"]
    fn live_prices() {
        let r = history("SOL", "crypto", "1h");
        assert!(r.contains("time,price") && r.lines().count() > 6, "{r}");
        let s = history("AAPL", "stock", "1mo");
        assert!(s.contains("Apple"), "{s}");
    }
}
