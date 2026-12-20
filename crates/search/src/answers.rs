//! Answers the notch's search gives on its own, before any app or file: a calculation ("340*12%", "sqrt(2)^3"),
//! a conversion ("5 km in miles", "72 f to c", "3.5 gb in mb"), a colour ("#ff2e88"), a web address ("github.com").
//! All worked out on the PC, instantly, nothing sent anywhere.

use crate::num;
use crate::rx;

/// Something the search can just tell you. `copy` is what Enter puts on the clipboard; `color` a swatch to show
/// (`#RRGGBB`); `url` an address Enter opens instead; `secret` keeps it out of clipboard history (a password).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub title: String,
    pub detail: String,
    pub copy: String,
    pub color: Option<String>,
    pub url: Option<String>,
    pub secret: bool,
}

impl Answer {
    pub(crate) fn new(title: impl Into<String>, detail: impl Into<String>, copy: impl Into<String>) -> Answer {
        Answer { title: title.into(), detail: detail.into(), copy: copy.into(), ..Default::default() }
    }
}

/// The answer to what's typed, if it's a colour, a web address, a conversion or a sum. Instant (microseconds).
pub fn for_query(query: &str) -> Option<Answer> {
    // "what is 15% of 80", "calculate 2^10", "convert 5 km to miles": the words around the sum don't matter
    let q = rx::remove_all(query.trim(), r"(?i)^(?:what(?:'s| is)|whats|calculate|calc|compute|how much is|convert|solve)\s+");
    let q = q.trim_end_matches(['?', ' ']);
    if q.is_empty() {
        return None;
    }
    colour(q).or_else(|| url(q)).or_else(|| convert(q)).or_else(|| calculate(q))
}

// ───── colours

fn colour(q: &str) -> Option<Answer> {
    let m = rx::captures(q, "^#?([0-9a-fA-F]{6}|[0-9a-fA-F]{3})$")?;
    if !q.starts_with('#') && !rx::is_match(q, "[a-fA-F]") {
        return None; // (six digits are a number)
    }
    let mut h = m.get(1).to_string();
    if h.len() == 3 {
        h = h.chars().flat_map(|c| [c, c]).collect();
    }
    let part = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    let hex = format!("#{}", h.to_uppercase());
    Some(Answer { color: Some(hex.clone()), ..Answer::new(hex.clone(), format!("rgb({}, {}, {}) · Enter copies", part(0), part(2), part(4)), hex) })
}

// ───── web addresses

fn url(q: &str) -> Option<Answer> {
    if q.contains(' ') || !rx::is_match(q, r"(?i)^(https?://)?([a-z0-9-]+\.)+[a-z]{2,}(/\S*)?$") {
        return None;
    }
    if rx::is_match(q, r"^\d+(\.\d+)+$") {
        return None; // a number like 1.5.2
    }
    let starts_http = q.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("http"));
    let url = if starts_http { q.to_string() } else { format!("https://{q}") };
    Some(Answer { url: Some(url.clone()), ..Answer::new(q, "Open in your browser", url) })
}

// ───── conversions

struct Unit {
    names: &'static [&'static str],
    group: &'static str,
    factor: f64,
    label: &'static str,
}

const fn u(names: &'static [&'static str], group: &'static str, factor: f64, label: &'static str) -> Unit {
    Unit { names, group, factor, label }
}

static UNITS: [Unit; 35] = [
    u(&["mm", "millimeter", "millimeters", "millimetre", "millimetres"], "len", 0.001, "mm"),
    u(&["cm", "centimeter", "centimeters", "centimetre", "centimetres"], "len", 0.01, "cm"),
    u(&["m", "meter", "meters", "metre", "metres"], "len", 1.0, "m"),
    u(&["km", "kilometer", "kilometers", "kilometre", "kilometres"], "len", 1000.0, "km"),
    u(&["in", "inch", "inches", "\""], "len", 0.0254, "in"),
    u(&["ft", "foot", "feet", "'"], "len", 0.3048, "ft"),
    u(&["yd", "yard", "yards"], "len", 0.9144, "yd"),
    u(&["mi", "mile", "miles"], "len", 1609.344, "mi"),
    u(&["mg", "milligram", "milligrams"], "mass", 0.000001, "mg"),
    u(&["g", "gram", "grams"], "mass", 0.001, "g"),
    u(&["kg", "kilo", "kilos", "kilogram", "kilograms"], "mass", 1.0, "kg"),
    u(&["t", "ton", "tons", "tonne", "tonnes"], "mass", 1000.0, "t"),
    u(&["oz", "ounce", "ounces"], "mass", 0.028349523125, "oz"),
    u(&["lb", "lbs", "pound", "pounds"], "mass", 0.45359237, "lb"),
    u(&["ml", "milliliter", "milliliters", "millilitre"], "vol", 0.001, "ml"),
    u(&["l", "liter", "liters", "litre", "litres"], "vol", 1.0, "L"),
    u(&["gal", "gallon", "gallons"], "vol", 3.785411784, "gal"),
    u(&["cup", "cups"], "vol", 0.2365882365, "cups"),
    u(&["b", "byte", "bytes"], "data", 1.0, "B"),
    u(&["kb", "kilobyte", "kilobytes"], "data", 1024.0, "KB"),
    u(&["mb", "megabyte", "megabytes"], "data", 1024.0 * 1024.0, "MB"),
    u(&["gb", "gigabyte", "gigabytes"], "data", 1024.0 * 1024.0 * 1024.0, "GB"),
    u(&["tb", "terabyte", "terabytes"], "data", 1024.0 * 1024.0 * 1024.0 * 1024.0, "TB"),
    u(&["ms", "millisecond", "milliseconds"], "time", 0.001, "ms"),
    u(&["s", "sec", "secs", "second", "seconds"], "time", 1.0, "s"),
    u(&["min", "mins", "minute", "minutes"], "time", 60.0, "min"),
    u(&["h", "hr", "hrs", "hour", "hours"], "time", 3600.0, "h"),
    u(&["day", "days"], "time", 86400.0, "days"),
    u(&["week", "weeks"], "time", 604800.0, "weeks"),
    u(&["kmh", "km/h", "kph"], "speed", 1.0 / 3.6, "km/h"),
    u(&["mph"], "speed", 0.44704, "mph"),
    u(&["m/s", "mps"], "speed", 1.0, "m/s"),
    u(&["c", "°c", "celsius"], "temp", 0.0, "°C"),
    u(&["f", "°f", "fahrenheit"], "temp", 0.0, "°F"),
    u(&["k", "kelvin"], "temp", 0.0, "K"),
];

fn find_unit(s: &str) -> Option<&'static Unit> {
    let name = s.trim().to_lowercase();
    UNITS.iter().find(|u| u.names.contains(&name.as_str()))
}

fn convert(q: &str) -> Option<Answer> {
    let m = rx::captures(q, r#"(?i)^\s*(-?[\d.,]+)\s*([a-z°/"']+)\s+(?:to|in|into|as|en|=)\s+([a-z°/"']+)\s*$"#)?;
    let v: f64 = m.get(1).replace(',', ".").parse().ok()?;
    let (from, to) = (find_unit(m.get(2))?, find_unit(m.get(3))?);
    if from.group != to.group {
        return None;
    }
    let result = if from.group == "temp" { temp(v, from.label, to.label) } else { v * from.factor / to.factor };
    let (text, raw_text) = (nice(result), raw(result));
    Some(Answer::new(format!("{text} {}", to.label), format!("{} {} · Enter copies {raw_text}", nice(v), from.label), raw_text))
}

fn temp(v: f64, from: &str, to: &str) -> f64 {
    let c = match from {
        "°F" => (v - 32.0) * 5.0 / 9.0,
        "K" => v - 273.15,
        _ => v,
    };
    match to {
        "°F" => c * 9.0 / 5.0 + 32.0,
        "K" => c + 273.15,
        _ => c,
    }
}

// ───── calculations

fn calculate(q: &str) -> Option<Answer> {
    let mut e = q.replace('×', "*").replace('÷', "/").replace(',', ".").replace(' ', "");
    if let Some(rest) = e.strip_prefix('=') {
        e = rest.to_string();
    }
    if rx::is_match(&e, r"^\d{4}-\d{1,2}-\d{1,2}$") {
        return None; // a date, not a sum
    }
    // "15% of 80" → 15/100*80
    e = rx::replace_all(&e, r"(?i)([\d.]+)%of", |m| format!("({}/100)*", m.get(1)));
    if !rx::is_match(&e, r"(?i)^[\d.+\-*/^%()a-z]+$") {
        return None;
    }
    if !rx::is_match(e.trim_start_matches(['-', '+']), r"[+\-*/^%(]|sqrt|pi|sin|cos|tan|log|ln|abs") {
        return None; // a lone number isn't a sum
    }
    if !rx::is_match(&e, r"\d|pi") {
        return None;
    }
    let mut p = Parser { s: e.to_lowercase().chars().collect(), i: 0, last_was_percent: false, depth: 0 };
    let r = p.expression()?;
    if p.i < p.s.len() || !r.is_finite() {
        return None;
    }
    Some(Answer::new(format!("= {}", nice(r)), "Enter copies the result", raw(r)))
}

/// For the clipboard: no thousands separators, so it pastes as a number anywhere.
fn raw(v: f64) -> String {
    if v.abs() >= 1e15 || v.abs() < 1e-9 && v != 0.0 {
        num::g6(v)
    } else {
        num::fixed(num::round(v, 6), 6, false)
    }
}

fn nice(v: f64) -> String {
    if v.abs() >= 1e15 || v.abs() < 1e-9 && v != 0.0 {
        num::g6(v)
    } else {
        num::fixed(num::round(v, 6), 6, true)
    }
}

/// + − × ÷, ^ powers, % (of what's before it: 340*12% = 40.8), brackets, sqrt sin cos tan log ln abs, pi.
struct Parser {
    s: Vec<char>,
    i: usize,
    last_was_percent: bool,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> char {
        self.s.get(self.i).copied().unwrap_or('\0')
    }

    fn expression(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while matches!(self.peek(), '+' | '-') {
            let op = self.peek();
            self.i += 1;
            let mut t = self.term()?;
            // "200 + 10%" means 200 plus 10 % of 200
            if self.last_was_percent {
                t *= v;
                self.last_was_percent = false;
            }
            v = if op == '+' { v + t } else { v - t };
        }
        Some(v)
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while matches!(self.peek(), '*' | '/') {
            let op = self.peek();
            self.i += 1;
            let f = self.power()?;
            self.last_was_percent = false;
            v = if op == '*' { v * f } else { v / f };
        }
        Some(v)
    }

    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if self.peek() == '^' {
            self.i += 1;
            self.depth += 1;
            if self.depth > 200 {
                return None;
            }
            let e = self.power()?;
            self.depth -= 1;
            return Some(b.powf(e));
        }
        Some(b)
    }

    fn unary(&mut self) -> Option<f64> {
        // (a thousand brackets or signs in a row would nest until the stack ran out: Pixo 2 crashed on that)
        self.depth += 1;
        if self.depth > 200 {
            return None;
        }
        let v = self.unary_inner();
        self.depth -= 1;
        v
    }

    fn unary_inner(&mut self) -> Option<f64> {
        if self.peek() == '-' {
            self.i += 1;
            return Some(-self.unary()?);
        }
        if self.peek() == '+' {
            self.i += 1;
            return self.unary();
        }
        let mut v = self.atom()?;
        self.last_was_percent = false;
        if self.peek() == '%' {
            self.i += 1;
            v /= 100.0;
            self.last_was_percent = true;
        }
        Some(v)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.peek() == '(' {
            self.i += 1;
            let v = self.expression()?;
            if self.peek() != ')' {
                return None;
            }
            self.i += 1;
            return Some(v);
        }
        if self.peek().is_alphabetic() {
            let start = self.i;
            while self.peek().is_alphabetic() {
                self.i += 1;
            }
            let name: String = self.s[start..self.i].iter().collect();
            match name.as_str() {
                "pi" => return Some(std::f64::consts::PI),
                "e" => return Some(std::f64::consts::E),
                _ => {}
            }
            self.depth += 1;
            if self.depth > 200 {
                return None;
            }
            let arg = self.atom()?;
            self.depth -= 1;
            return match name.as_str() {
                "sqrt" => Some(arg.sqrt()),
                "sin" => Some(arg.to_radians().sin()),
                "cos" => Some(arg.to_radians().cos()),
                "tan" => Some(arg.to_radians().tan()),
                "log" => Some(arg.log10()),
                "ln" => Some(arg.ln()),
                "abs" => Some(arg.abs()),
                _ => None,
            };
        }
        let start = self.i;
        while self.peek().is_ascii_digit() || self.peek() == '.' {
            self.i += 1;
        }
        if start == self.i {
            return None;
        }
        self.s[start..self.i].iter().collect::<String>().parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(q: &str) -> Option<String> {
        for_query(q).map(|a| a.title)
    }

    #[test]
    fn sums() {
        assert_eq!(title("340*12%").as_deref(), Some("= 40.8"));
        assert_eq!(title("sqrt(2)^3").as_deref(), Some("= 2.828427"));
        assert_eq!(title("what is 15% of 80").as_deref(), Some("= 12"));
        assert_eq!(title("calculate 2^10").as_deref(), Some("= 1,024"));
        assert_eq!(title("200 + 10%").as_deref(), Some("= 220"));
        assert_eq!(title("200 - 10%").as_deref(), Some("= 180"));
        assert_eq!(title("=1,5*2").as_deref(), Some("= 3"));
        assert_eq!(title("7 × 6 ÷ 2").as_deref(), Some("= 21"));
        assert_eq!(title("2^3^2").as_deref(), Some("= 512"));
        assert_eq!(title("-(3+4)*2").as_deref(), Some("= -14"));
        assert_eq!(title("sin30 + cos(60)").as_deref(), Some("= 1"));
        assert_eq!(title("log(1000)+ln(e)").as_deref(), Some("= 4"));
        assert_eq!(title("abs(-5)+pi").as_deref(), Some("= 8.141593"));
        assert_eq!(title("10^20").as_deref(), Some("= 1E+20"));
        assert_eq!(title("pi").as_deref(), Some("= 3.141593"));
        assert_eq!(for_query("1000*1000").map(|a| a.copy).as_deref(), Some("1000000"));
        assert_eq!(for_query("1000*1000").map(|a| a.detail).as_deref(), Some("Enter copies the result"));
    }

    #[test]
    fn not_sums() {
        for q in ["42", "-42", "hello", "2026-12-25", "1/0", "sqrt(-1)", "2+", "(2+3", "foo(2)", "1.2.3+1", "", "?", "what is love", "tan"] {
            assert_eq!(title(q), None, "{q}");
        }
        assert_eq!(title(&"(".repeat(5000)), None);
        assert_eq!(title(&format!("{}1", "-".repeat(5000))), None);
    }

    #[test]
    fn conversions() {
        let a = for_query("5 km in miles").expect("km");
        assert_eq!((a.title.as_str(), a.detail.as_str(), a.copy.as_str()), ("3.106856 mi", "5 km · Enter copies 3.106856", "3.106856"));
        assert_eq!(title("72 f to c").as_deref(), Some("22.222222 °C"));
        assert_eq!(title("3.5 gb in mb").as_deref(), Some("3,584 MB"));
        assert_eq!(for_query("3.5 gb in mb").map(|a| a.copy).as_deref(), Some("3584"));
        assert_eq!(title("convert 5 km to miles").as_deref(), Some("3.106856 mi"));
        assert_eq!(title("0 c to k").as_deref(), Some("273.15 K"));
        assert_eq!(title("1,5 h in min").as_deref(), Some("90 min"));
        assert_eq!(title("6' in cm").as_deref(), Some("182.88 cm"));
        assert_eq!(title("100 KM/H = mph").as_deref(), Some("62.137119 mph"));
        assert_eq!(title("5 km in kg"), None);
        assert_eq!(title("5 parsecs in km"), None);
    }

    #[test]
    fn colours_and_addresses() {
        let a = for_query("#ff2e88").expect("colour");
        assert_eq!((a.title.as_str(), a.detail.as_str(), a.color.as_deref()), ("#FF2E88", "rgb(255, 46, 136) · Enter copies", Some("#FF2E88")));
        assert_eq!(title("#abc").as_deref(), Some("#AABBCC"));
        assert_eq!(title("ff2e88").as_deref(), Some("#FF2E88"));
        assert_eq!(title("123456"), None); // a number, not a colour
        assert_eq!(for_query("#123456").and_then(|a| a.color).as_deref(), Some("#123456"));

        let a = for_query("github.com").expect("address");
        assert_eq!((a.title.as_str(), a.detail.as_str(), a.url.as_deref()), ("github.com", "Open in your browser", Some("https://github.com")));
        assert_eq!(for_query("HTTP://Example.org/a?b=1").and_then(|a| a.url).as_deref(), Some("HTTP://Example.org/a?b=1"));
        assert_eq!(for_query("1.5.2").and_then(|a| a.url), None);
        assert_eq!(for_query("not a site.com").and_then(|a| a.url), None);
    }
}
