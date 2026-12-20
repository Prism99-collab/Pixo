//! Numbers written the way Pixo 2 (.NET) wrote them, so every answer reads the same: fifteen significant digits at
//! most, then so many decimals, no trailing zeros.

/// .NET's `Math.Round(v, digits)`: to the nearest, a tie to the even one.
pub(crate) fn round(v: f64, digits: u32) -> f64 {
    if v.abs() < 1e16 {
        let p = 10f64.powi(digits as i32);
        (v * p).round_ties_even() / p
    } else {
        v
    }
}

/// The digits of `v` (no sign, no point) to `sig` significant digits, and the power of ten of the first one.
fn digits(v: f64, sig: usize) -> (Vec<u8>, i32) {
    let text = format!("{:.*e}", sig - 1, v.abs());
    let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
    (mantissa.bytes().filter(u8::is_ascii_digit).collect(), exp.parse().unwrap_or(0))
}

/// .NET's `"0.######"` (as many `#` as `max_decimals`) or, grouped, `"#,0.######"`, with a dot for decimals.
pub(crate) fn fixed(v: f64, max_decimals: usize, group: bool) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 {
        return "0".into();
    }
    let (d, exp) = digits(v, 15);
    let point = exp + 1; // how many digits come before the decimal point
    let (mut int, mut frac): (Vec<u8>, Vec<u8>) = if point <= 0 {
        (vec![b'0'], std::iter::repeat_n(b'0', (-point) as usize).chain(d.iter().copied()).collect())
    } else if point as usize >= d.len() {
        (d.iter().copied().chain(std::iter::repeat_n(b'0', point as usize - d.len())).collect(), Vec::new())
    } else {
        (d[..point as usize].to_vec(), d[point as usize..].to_vec())
    };
    if frac.len() > max_decimals {
        let up = frac[max_decimals] >= b'5';
        frac.truncate(max_decimals);
        if up {
            // one more on the last digit kept, carried as far as it goes
            let mut carry = true;
            for digit in frac.iter_mut().rev().chain(int.iter_mut().rev()) {
                if *digit == b'9' {
                    *digit = b'0';
                } else {
                    *digit += 1;
                    carry = false;
                    break;
                }
            }
            if carry {
                int.insert(0, b'1');
            }
        }
    }
    while frac.last() == Some(&b'0') {
        frac.pop();
    }
    let mut out = String::with_capacity(int.len() + frac.len() + 8);
    // (a small negative that rounds to nothing is "0", not .NET's "-0")
    if v < 0.0 && int.iter().chain(frac.iter()).any(|&x| x != b'0') {
        out.push('-');
    }
    for (i, digit) in int.iter().enumerate() {
        if group && i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*digit as char);
    }
    if !frac.is_empty() {
        out.push('.');
        out.extend(frac.iter().map(|&x| x as char));
    }
    out
}

/// .NET's `"G6"`: six significant digits, with an exponent (`1.5E+20`) when very large or very small.
pub(crate) fn g6(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 {
        return "0".into();
    }
    let (mut d, exp) = digits(v, 6);
    if (-5..6).contains(&exp) {
        return fixed(v, (5 - exp).max(0) as usize, false);
    }
    while d.len() > 1 && d.last() == Some(&b'0') {
        d.pop();
    }
    let mut out = String::new();
    if v < 0.0 {
        out.push('-');
    }
    out.push(d[0] as char);
    if d.len() > 1 {
        out.push('.');
        out.extend(d[1..].iter().map(|&x| x as char));
    }
    out.push_str(&format!("E{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs()));
    out
}

/// A whole number with a comma between thousands (`1,234,567`).
#[cfg(test)]
pub(crate) fn grouped(n: i64) -> String {
    fixed(n as f64, 0, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_like_dotnet() {
        assert_eq!(round(2.5, 0), 2.0);
        assert_eq!(round(3.5, 0), 4.0);
        assert_eq!(round(1.2345678, 6), 1.234568);
        assert_eq!(round(1e20, 2), 1e20);
    }

    #[test]
    fn fixed_decimals() {
        assert_eq!(fixed(40.8, 6, true), "40.8");
        assert_eq!(fixed(0.1 + 0.2, 6, false), "0.3");
        assert_eq!(fixed(1234567.891, 6, true), "1,234,567.891");
        assert_eq!(fixed(1234567.891, 6, false), "1234567.891");
        assert_eq!(fixed(1000.0, 6, true), "1,000");
        assert_eq!(fixed(999.9999999, 6, true), "1,000");
        assert_eq!(fixed(0.000001, 6, false), "0.000001");
        assert_eq!(fixed(0.0000004, 6, false), "0");
        assert_eq!(fixed(-0.0000004, 6, false), "0");
        assert_eq!(fixed(-12.5, 2, false), "-12.5");
        assert_eq!(fixed(2.005, 2, false), "2.01"); // (fifteen digits first: 2.00500000000000, then half up)
        assert_eq!(fixed(123456789012.345678, 6, false), "123456789012.346");
        assert_eq!(fixed(5e14, 6, true), "500,000,000,000,000");
        assert_eq!(fixed(0.5, 0, false), "1");
        assert_eq!(fixed(f64::NAN, 2, false), "");
    }

    #[test]
    fn general_six() {
        assert_eq!(g6(1.5e20), "1.5E+20");
        assert_eq!(g6(1.23456789e-10), "1.23457E-10");
        assert_eq!(g6(-2e15), "-2E+15");
        assert_eq!(g6(1234.5678), "1234.57");
        assert_eq!(g6(0.00012), "0.00012");
        assert_eq!(g6(0.0), "0");
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(grouped(-42), "-42");
    }
}
