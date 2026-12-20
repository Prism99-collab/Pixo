use super::rates::Rates;
use pixo_search::converter::{self as cv, CATEGORIES};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FIRST: [&str; 13] = [
    "EUR", "USD", "GBP", "MAD", "JPY", "CHF", "CAD", "AUD", "CNY", "INR", "AED", "SAR", "TRY",
];

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "PascalCase", default)]
pub struct State {
    pub mode: String,
    pub cat: String,
    pairs: BTreeMap<String, [String; 2]>,
    cur: [String; 2],
    pub value: String,
}
impl Default for State {
    fn default() -> Self {
        Self {
            mode: "units".into(),
            cat: "Length".into(),
            pairs: BTreeMap::new(),
            cur: ["EUR".into(), "USD".into()],
            value: "100".into(),
        }
    }
}
impl State {
    pub fn normalize(&mut self) {
        if !self.money() {
            self.mode = "units".into();
        }
        if cv::find(&self.cat).is_none() {
            self.cat = CATEGORIES[0].key.into();
        }
        if self.cur[0] == self.cur[1]
            || self
                .cur
                .iter()
                .any(|s| s.len() != 3 || !s.bytes().all(|b| b.is_ascii_uppercase()))
        {
            self.cur = Self::default().cur;
        }
        self.pairs
            .retain(|cat, p| p[0] != p[1] && p.iter().all(|k| cv::find_unit(cat, k).is_some()));
        if cv::try_parse(&self.value).is_none() {
            self.value = "100".into();
        }
    }
    pub fn money(&self) -> bool {
        self.mode == "currency"
    }
    pub fn pair(&self) -> [&str; 2] {
        if self.money() {
            return self.cur.each_ref().map(String::as_str);
        }
        let cat = cv::find(&self.cat).unwrap_or(&CATEGORIES[0]);
        self.pairs
            .get(&self.cat)
            .map(|p| p.each_ref().map(String::as_str))
            .unwrap_or([cat.from, cat.to])
    }
    pub fn pick(&mut self, side: usize, key: &str) {
        let mut pair = self.pair().map(String::from);
        if key == pair[1 - side] {
            pair.swap(0, 1);
        } else {
            pair[side] = key.into();
        }
        if self.money() {
            self.cur = pair;
        } else {
            self.pairs.insert(self.cat.clone(), pair);
        }
    }
    pub fn result(&self, value: f64, to: &str, rates: &Rates) -> Option<String> {
        let from = self.pair()[0];
        if self.money() {
            return Some(cv::money(rates.amount(from, to, value)?, true));
        }
        let v = cv::convert(&self.cat, from, to, value);
        v.is_finite().then(|| cv::format(v))
    }
    pub fn symbol(&self, key: &str) -> String {
        match key {
            "C" | "F" => format!("°{key}"),
            "ms" if self.cat == "Speed" => "m/s".into(),
            "kmh" => "km/h".into(),
            "fts" => "ft/s".into(),
            "floz" => "fl oz".into(),
            "galuk" => "gal UK".into(),
            k if k.ends_with('2') => format!("{}²", &k[..k.len() - 1]),
            k if k.ends_with('3') => format!("{}³", &k[..k.len() - 1]),
            _ => key.into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_every_pair_and_swaps_if_the_other_side_is_picked() {
        let mut s = State::default();
        for cat in CATEGORIES {
            s.cat = cat.key.into();
            s.pick(0, cat.to);
            assert_eq!(s.pair(), [cat.to, cat.from]);
        }
        let mut loaded: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        loaded.normalize();
        for cat in CATEGORIES {
            loaded.cat = cat.key.into();
            assert_eq!(loaded.pair(), [cat.to, cat.from]);
        }
    }
    #[test]
    fn validates_pixo_two_saved_choices() {
        let mut s:State=serde_json::from_str(r#"{"Cat":"Unknown","Cur":["USD","USD"],"Pairs":{"Length":["cm","unknown"]},"Value":"2,5"}"#).unwrap();
        s.normalize();
        assert_eq!(s.pair(), State::default().pair());
        assert_eq!(cv::try_parse(&s.value), Some(2.5));
        s.mode = "currency".into();
        assert_eq!(s.pair(), ["EUR", "USD"]);
    }
}
