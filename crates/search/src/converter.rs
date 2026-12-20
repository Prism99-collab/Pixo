//! The Converter page's units: eight categories, each unit a factor to its category's base unit (metre, kilogram,
//! litre, metre per second, square metre, byte, second); temperature is the one that needs its own formulas.
//! Numbers are read with a comma or a dot for decimals and shown with up to six significant digits.
//!
//! Everything here is instant (plain arithmetic on a fixed table).

use crate::num;

/// A unit: its key (what's saved), its English name (looked up for the other languages by the page), and how many
/// of its category's base unit it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Unit {
    pub key: &'static str,
    pub name: &'static str,
    pub factor: f64,
}

/// A category, and the pair of units it opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Category {
    pub key: &'static str,
    pub units: &'static [Unit],
    pub from: &'static str,
    pub to: &'static str,
}

const fn u(key: &'static str, name: &'static str, factor: f64) -> Unit {
    Unit { key, name, factor }
}

pub static CATEGORIES: [Category; 8] = [
    Category {
        key: "Length",
        units: &[
            u("mm", "Millimetre", 0.001),
            u("cm", "Centimetre", 0.01),
            u("m", "Metre", 1.0),
            u("km", "Kilometre", 1000.0),
            u("in", "Inch", 0.0254),
            u("ft", "Foot", 0.3048),
            u("yd", "Yard", 0.9144),
            u("mi", "Mile", 1609.344),
            u("nmi", "Nautical mile", 1852.0),
        ],
        from: "cm",
        to: "in",
    },
    Category {
        key: "Weight",
        units: &[
            u("mg", "Milligram", 1e-6),
            u("g", "Gram", 0.001),
            u("kg", "Kilogram", 1.0),
            u("t", "Tonne", 1000.0),
            u("oz", "Ounce", 0.028349523125),
            u("lb", "Pound", 0.45359237),
            u("st", "Stone", 6.35029318),
        ],
        from: "kg",
        to: "lb",
    },
    Category { key: "Temperature", units: &[u("C", "Celsius", 1.0), u("F", "Fahrenheit", 1.0), u("K", "Kelvin", 1.0)], from: "C", to: "F" },
    Category {
        key: "Volume",
        units: &[
            u("ml", "Millilitre", 0.001),
            u("cl", "Centilitre", 0.01),
            u("l", "Litre", 1.0),
            u("m3", "Cubic metre", 1000.0),
            u("tsp", "Teaspoon", 0.00492892159375),
            u("tbsp", "Tablespoon", 0.01478676478125),
            u("floz", "Fluid ounce (US)", 0.0295735295625),
            u("cup", "Cup (US)", 0.2365882365),
            u("pt", "Pint (US)", 0.473176473),
            u("gal", "Gallon (US)", 3.785411784),
            u("galuk", "Gallon (UK)", 4.54609),
        ],
        from: "l",
        to: "gal",
    },
    Category {
        key: "Speed",
        units: &[
            u("ms", "Metre per second", 1.0),
            u("kmh", "Kilometre per hour", 1.0 / 3.6),
            u("mph", "Mile per hour", 0.44704),
            u("kn", "Knot", 1852.0 / 3600.0),
            u("fts", "Foot per second", 0.3048),
        ],
        from: "kmh",
        to: "mph",
    },
    Category {
        key: "Area",
        units: &[
            u("mm2", "Square millimetre", 1e-6),
            u("cm2", "Square centimetre", 1e-4),
            u("m2", "Square metre", 1.0),
            u("ha", "Hectare", 1e4),
            u("km2", "Square kilometre", 1e6),
            u("in2", "Square inch", 0.00064516),
            u("ft2", "Square foot", 0.09290304),
            u("yd2", "Square yard", 0.83612736),
            u("ac", "Acre", 4046.8564224),
            u("mi2", "Square mile", 2589988.110336),
        ],
        from: "m2",
        to: "ft2",
    },
    Category {
        key: "Data",
        units: &[
            u("bit", "Bit", 0.125),
            u("B", "Byte", 1.0),
            u("KB", "Kilobyte", 1e3),
            u("MB", "Megabyte", 1e6),
            u("GB", "Gigabyte", 1e9),
            u("TB", "Terabyte", 1e12),
            u("KiB", "Kibibyte", 1024.0),
            u("MiB", "Mebibyte", 1048576.0),
            u("GiB", "Gibibyte", 1073741824.0),
            u("TiB", "Tebibyte", 1099511627776.0),
            u("Mbit", "Megabit", 125000.0),
        ],
        from: "GB",
        to: "GiB",
    },
    Category {
        key: "Time",
        units: &[
            u("ms", "Millisecond", 0.001),
            u("s", "Second", 1.0),
            u("min", "Minute", 60.0),
            u("h", "Hour", 3600.0),
            u("d", "Day", 86400.0),
            u("wk", "Week", 604800.0),
            u("mo", "Month", 2629800.0), // (a month: 30.44 days; a year: 365.25)
            u("yr", "Year", 31557600.0),
        ],
        from: "h",
        to: "min",
    },
];

pub fn find(cat: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.key == cat)
}

pub fn find_unit(cat: &str, unit: &str) -> Option<&'static Unit> {
    find(cat)?.units.iter().find(|u| u.key == unit)
}

/// `v` of `from` in `to`. NaN when the category or a unit isn't known.
pub fn convert(cat: &str, from: &str, to: &str, v: f64) -> f64 {
    if cat == "Temperature" {
        let c = match from {
            "F" => (v - 32.0) * 5.0 / 9.0,
            "K" => v - 273.15,
            _ => v,
        };
        return match to {
            "F" => c * 9.0 / 5.0 + 32.0,
            "K" => c + 273.15,
            _ => c,
        };
    }
    match (find_unit(cat, from), find_unit(cat, to)) {
        (Some(f), Some(t)) => v * f.factor / t.factor,
        _ => f64::NAN,
    }
}

/// "1,5", "1.5", "1 234,5", "1,234.5" and "-3" all read; anything else is not a number.
pub fn try_parse(s: &str) -> Option<f64> {
    // Arabic-Indic digits and the Arabic decimal sign, spaces of any kind (French groups with U+202F) and underscores
    let mut t = String::with_capacity(s.len());
    for ch in s.trim().chars() {
        match ch {
            '\u{0660}'..='\u{0669}' => t.push((b'0' + (ch as u32 - 0x0660) as u8) as char),
            '\u{06F0}'..='\u{06F9}' => t.push((b'0' + (ch as u32 - 0x06F0) as u8) as char),
            '\u{066B}' => t.push('.'),
            '\u{066C}' | '_' | '\'' => {}
            _ if ch.is_whitespace() => {}
            _ => t.push(ch),
        }
    }
    let (comma, dot) = (t.rfind(','), t.rfind('.'));
    // both marks: the last one is the decimal ("1,234.5", "1.234,5"); one mark used twice groups thousands ("1.234.567")
    let t = match (comma, dot) {
        (Some(c), Some(d)) if c > d => t.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => t.replace(',', ""),
        _ if t.matches(',').count() > 1 => t.replace(',', ""),
        _ if t.matches('.').count() > 1 => t.replace('.', ""),
        _ => t.replace(',', "."),
    };
    // (only what .NET read as a number: digits, a sign, a point, an exponent; not Rust's "inf" and "nan")
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')) {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// An amount of money: two decimals at most. A grouped display like "1,250" means 1.25 to a comma-decimal user:
/// never feed groups back to the editor (`group: false` there).
pub fn money(value: f64, group: bool) -> String {
    if (1.0..1e15).contains(&value.abs()) {
        num::fixed(num::round(value, 2), 2, group)
    } else {
        format(value)
    }
}

/// Up to six significant digits, no trailing zeros, a dot for decimals (very large or tiny: with an exponent).
pub fn format(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let a = v.abs();
    if a == 0.0 {
        return "0".into();
    }
    if !(1e-6..1e15).contains(&a) {
        return num::g6(v);
    }
    let decimals = (6 - (a.log10().floor() as i32 + 1)).clamp(0, 12) as u32;
    num::fixed(num::round(v, decimals), 12, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_opens_on_units_it_has() {
        for c in &CATEGORIES {
            assert!(find_unit(c.key, c.from).is_some() && find_unit(c.key, c.to).is_some(), "{}", c.key);
            assert_eq!(find(c.key).map(|f| f.key), Some(c.key));
        }
        assert!(find("Money").is_none() && find_unit("Length", "kg").is_none());
    }

    #[test]
    fn converts() {
        assert_eq!(format(convert("Length", "cm", "in", 2.54)), "1");
        assert_eq!(format(convert("Length", "mi", "km", 1.0)), "1.60934");
        assert_eq!(format(convert("Temperature", "C", "F", 100.0)), "212");
        assert_eq!(format(convert("Temperature", "F", "C", -40.0)), "-40");
        assert_eq!(format(convert("Temperature", "K", "C", 0.0)), "-273.15");
        assert_eq!(format(convert("Data", "GB", "GiB", 1.0)), "0.931323");
        assert_eq!(format(convert("Time", "h", "min", 1.5)), "90");
        assert_eq!(format(convert("Speed", "kmh", "mph", 100.0)), "62.1371");
        assert!(convert("Length", "cm", "nope", 1.0).is_nan() && convert("Nope", "a", "b", 1.0).is_nan());
    }

    #[test]
    fn reads_numbers() {
        assert_eq!(try_parse("1,5"), Some(1.5));
        assert_eq!(try_parse("1.5"), Some(1.5));
        assert_eq!(try_parse("1 234,5"), Some(1234.5));
        assert_eq!(try_parse("1\u{202F}234,5"), Some(1234.5));
        assert_eq!(try_parse("1,234.5"), Some(1234.5));
        assert_eq!(try_parse("1.234,5"), Some(1234.5));
        assert_eq!(try_parse("1.234.567"), Some(1234567.0));
        assert_eq!(try_parse("1,234,567"), Some(1234567.0));
        assert_eq!(try_parse("-3"), Some(-3.0));
        assert_eq!(try_parse("١٢٫٥"), Some(12.5));
        assert_eq!(try_parse("۱۲"), Some(12.0));
        assert_eq!(try_parse("1_000'000"), Some(1000000.0));
        assert_eq!(try_parse("1e3"), Some(1000.0));
        for bad in ["", "   ", "abc", "1.5x", "inf", "nan", "infinity", "--1", "1e999"] {
            assert_eq!(try_parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn shows_numbers() {
        assert_eq!(format(1234.5678), "1234.57");
        assert_eq!(format(0.000123456789), "0.000123457");
        assert_eq!(format(123456789.0), "123456789");
        assert_eq!(format(0.5), "0.5");
        assert_eq!(format(0.0), "0");
        assert_eq!(format(1e-7), "1E-07");
        assert_eq!(format(2.5e15), "2.5E+15");
        assert_eq!(format(f64::INFINITY), "");
        assert_eq!(money(1250.0, true), "1,250");
        assert_eq!(money(1250.0, false), "1250");
        assert_eq!(money(1234.567, true), "1,234.57");
        assert_eq!(money(0.12345, true), "0.12345");
        assert_eq!(money(-3.5, true), "-3.5");
    }
}
