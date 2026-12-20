use pixo_core::{http, store, time, Wake};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver},
};

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Rates {
    pub date: String,
    pub per_eur: BTreeMap<String, f64>,
    fetched_utc: String,
    pub source: String,
}
impl Rates {
    pub fn fresh(&self) -> bool {
        self.source == "er"
            && time::parse_iso(&self.fetched_utc)
                .is_some_and(|ts| (0..21600).contains(&(time::now_unix() - ts)))
    }
    pub fn amount(&self, from: &str, to: &str, value: f64) -> Option<f64> {
        let a = *self.per_eur.get(from)?;
        let b = *self.per_eur.get(to)?;
        let result = value / a * b;
        (a > 0. && b > 0. && result.is_finite()).then_some(result)
    }
}
fn parse(data: &serde_json::Value, source: &str) -> Option<Rates> {
    let mut map = BTreeMap::new();
    for (k, v) in data.get("rates")?.as_object()? {
        if k.len() != 3 || !k.bytes().all(|b| b.is_ascii_uppercase()) {
            continue;
        }
        if let Some(rate) = v.as_f64().filter(|r| *r > 0. && r.is_finite()) {
            map.insert(k.clone(), rate);
        }
    }
    if !map.contains_key("USD") {
        return None;
    }
    map.insert("EUR".into(), 1.);
    let date = data["date"].as_str().map(String::from).or_else(|| {
        data["time_last_update_unix"]
            .as_i64()
            .filter(|n| *n > 0 && *n < 4102444800)
            .map(|ts| time::iso_utc(ts).chars().take(10).collect())
    })?;
    Some(Rates {
        date,
        per_eur: map,
        fetched_utc: time::iso_utc(time::now_unix()),
        source: source.into(),
    })
}
pub fn request(wake: Wake) -> Receiver<Option<Rates>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = [
            ("https://open.er-api.com/v6/latest/EUR", "er"),
            ("https://api.frankfurter.dev/v1/latest?base=EUR", "ecb"),
            ("https://api.frankfurter.app/latest", "ecb"),
        ]
        .into_iter()
        .find_map(|(url, source)| {
            let res = http::send(&http::Request::get(url).timeout(8000)).ok()?;
            if !res.ok() {
                return None;
            }
            parse(&res.json().ok()?, source)
        });
        if let Some(r) = &result {
            store::save("fx.json", r);
        }
        let _ = tx.send(result);
        wake();
    });
    rx
}
#[test]
#[ignore = "requires public exchange rates and an isolated profile"]
fn live_exchange_rates() {
    assert!(pixo_core::paths::is_test_copy());
    let rates = request(pixo_core::no_wake())
        .recv_timeout(std::time::Duration::from_secs(45)).expect("worker finished")
        .expect("at least one source answered");
    assert!(rates.amount("EUR","USD",1.0).is_some());
    let saved: Rates = store::load("fx.json").expect("cache saved");
    assert_eq!(rates.per_eur, saved.per_eur);
}

#[test]
fn invalid_rates_never_replace_the_cache() {
    use serde_json::json;
    assert!(parse(&json!({"rates":{"USD":0},"date":"2026-01-01"}), "ecb").is_none());
    let rates = parse(
        &json!({"rates":{"USD":1.5,"MAD":12,"GBP":-1},"date":"2026-01-01"}),
        "ecb",
    )
    .unwrap();
    assert_eq!(rates.amount("USD", "MAD", 10.), Some(80.));
    assert_eq!(rates.amount("GBP", "MAD", 10.), None);
}
