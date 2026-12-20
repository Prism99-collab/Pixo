//! Small text helpers the readers, writers and web tools share.

use windows::Win32::Globalization::{NormalizeString, NormalizationD};

/// The first `n` characters of `s`.
pub(crate) fn prefix(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// How many characters (not bytes).
pub(crate) fn len(s: &str) -> usize {
    s.chars().count()
}

/// The longest start of `s` that fits in `n` UTF-16 units (what Office counts), never cutting a character in two.
pub(crate) fn prefix_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// A character taken apart by Windows (é → e + ´), as .NET's `Normalize(FormD)` does.
fn decomposed(c: char) -> Vec<char> {
    let mut src = [0u16; 2];
    let src = c.encode_utf16(&mut src);
    let mut dst = [0u16; 16];
    let n = unsafe { NormalizeString(NormalizationD, src, Some(&mut dst)) };
    if n <= 0 {
        return vec![c];
    }
    char::decode_utf16(dst[..(n as usize).min(dst.len())].iter().copied()).map(|r| r.unwrap_or(c)).collect()
}

/// Accents and other marks that sit on a letter.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6DC | 0x6DF..=0x6E4 | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// How searches compare text (Pixo 2's TextFold): lower case, accents gone ("Résumé" is "resume").
pub(crate) fn fold(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii() {
                return c.to_ascii_lowercase();
            }
            let lower = c.to_lowercase().next().unwrap_or(c);
            match decomposed(lower).first() {
                Some(&d) if !is_mark(d) => d,
                _ => lower,
            }
        })
        .collect()
}

/// The plain ASCII letter under an accented one PDF's fonts don't have ("ā" → 'a'); `None` when there isn't one.
pub(crate) fn ascii_base(c: char) -> Option<u8> {
    let plain: Vec<char> = decomposed(c).into_iter().filter(|&d| !is_mark(d)).collect();
    match plain[..] {
        [one] if (' '..'\u{7F}').contains(&one) => Some(one as u8),
        _ => None,
    }
}

/// Bytes 0x80–0x9F of Windows-1252 (WinAnsi), where it differs from Latin-1. 0: no character there.
pub(crate) const CP1252_HIGH: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

/// Windows-1252 bytes as text (what a page without a charset usually is when it isn't UTF-8).
pub(crate) fn from_cp1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F if CP1252_HIGH[(b - 0x80) as usize] != '\0' => CP1252_HIGH[(b - 0x80) as usize],
            _ => b as char,
        })
        .collect()
}

/// `%41%C3%A9` → "Aé" (what can't be decoded is left as it is).
pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ───────────────────────────── HTML entities ─────────────────────────────

/// U+00A0…U+00FF, in order.
const LATIN1: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest \
Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig \
agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";

/// U+0391… (capitals) and U+03B1… (small), in order; `-` where the block has no letter.
const GREEK_UPPER: &str = "Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota Kappa Lambda Mu Nu Xi Omicron Pi Rho - Sigma Tau Upsilon Phi Chi Psi Omega";
const GREEK_LOWER: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigmaf sigma tau upsilon phi chi psi omega";

const OTHERS: &[(&str, u32)] = &[
    ("quot", 34), ("amp", 38), ("apos", 39), ("lt", 60), ("gt", 62), ("OElig", 338), ("oelig", 339), ("Scaron", 352), ("scaron", 353), ("Yuml", 376), ("fnof", 402), ("circ", 710),
    ("tilde", 732), ("thetasym", 977), ("upsih", 978), ("piv", 982), ("ensp", 8194), ("emsp", 8195), ("thinsp", 8201), ("zwnj", 8204), ("zwj", 8205), ("lrm", 8206), ("rlm", 8207),
    ("ndash", 8211), ("mdash", 8212), ("lsquo", 8216), ("rsquo", 8217), ("sbquo", 8218), ("ldquo", 8220), ("rdquo", 8221), ("bdquo", 8222), ("dagger", 8224), ("Dagger", 8225),
    ("bull", 8226), ("hellip", 8230), ("permil", 8240), ("prime", 8242), ("Prime", 8243), ("lsaquo", 8249), ("rsaquo", 8250), ("oline", 8254), ("frasl", 8260), ("euro", 8364),
    ("image", 8465), ("weierp", 8472), ("real", 8476), ("trade", 8482), ("alefsym", 8501), ("larr", 8592), ("uarr", 8593), ("rarr", 8594), ("darr", 8595), ("harr", 8596),
    ("crarr", 8629), ("lArr", 8656), ("uArr", 8657), ("rArr", 8658), ("dArr", 8659), ("hArr", 8660), ("forall", 8704), ("part", 8706), ("exist", 8707), ("empty", 8709),
    ("nabla", 8711), ("isin", 8712), ("notin", 8713), ("ni", 8715), ("prod", 8719), ("sum", 8721), ("minus", 8722), ("lowast", 8727), ("radic", 8730), ("prop", 8733),
    ("infin", 8734), ("ang", 8736), ("and", 8743), ("or", 8744), ("cap", 8745), ("cup", 8746), ("int", 8747), ("there4", 8756), ("sim", 8764), ("cong", 8773), ("asymp", 8776),
    ("ne", 8800), ("equiv", 8801), ("le", 8804), ("ge", 8805), ("sub", 8834), ("sup", 8835), ("nsub", 8836), ("sube", 8838), ("supe", 8839), ("oplus", 8853), ("otimes", 8855),
    ("perp", 8869), ("sdot", 8901), ("lceil", 8968), ("rceil", 8969), ("lfloor", 8970), ("rfloor", 8971), ("lang", 9001), ("rang", 9002), ("loz", 9674), ("spades", 9824),
    ("clubs", 9827), ("hearts", 9829), ("diams", 9830),
];

fn entity(name: &str) -> Option<char> {
    let in_row = |row: &str, base: u32| row.split(' ').position(|n| n == name).and_then(|i| char::from_u32(base + i as u32));
    if let Some(digits) = name.strip_prefix('#') {
        let code = match digits.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => digits.parse().ok()?,
        };
        return char::from_u32(code).filter(|&c| c != '\0');
    }
    OTHERS.iter().find(|(n, _)| *n == name).and_then(|&(_, code)| char::from_u32(code)).or_else(|| in_row(LATIN1, 0xA0)).or_else(|| in_row(GREEK_UPPER, 0x391)).or_else(|| in_row(GREEK_LOWER, 0x3B1))
}

/// `&amp;`, `&eacute;`, `&#233;`, `&#xE9;` as their characters (.NET's `WebUtility.HtmlDecode`): the HTML 4 names;
/// anything else is left as written.
pub(crate) fn html_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        // (the longest name is 8 letters; a number is at most "#x10FFFF")
        match rest[1..].char_indices().take(10).find(|&(_, c)| c == ';').and_then(|(semi, _)| entity(&rest[1..1 + semi]).map(|c| (c, semi))) {
            Some((c, semi)) => {
                out.push(c);
                rest = &rest[semi + 2..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A number the way .NET's `"0.###"` writes it: at most `decimals`, none it doesn't need.
pub(crate) fn num(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let scale = 10f64.powi(decimals as i32);
    let mut s = format!("{:.*}", decimals, (v * scale).round() / scale);
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_by_characters() {
        assert_eq!((prefix("héllo", 2), prefix("hé", 9), len("héllo")), ("hé", "hé", 5));
        assert_eq!((prefix_utf16("ab😀cd", 3), prefix_utf16("ab😀cd", 4), prefix_utf16("abc", 9)), ("ab", "ab😀", "abc"));
    }

    #[test]
    fn folds_and_strips_accents() {
        assert_eq!(fold("Résumé ÇA Ünï"), "resume ca uni");
        assert_eq!(fold("plain"), "plain");
        assert_eq!(fold("شكرا 😀"), "شكرا 😀");
        assert_eq!((ascii_base('ā'), ascii_base('ł'), ascii_base('中'), ascii_base('ǆ')), (Some(b'a'), None, None, None));
    }

    #[test]
    fn decodes_html() {
        assert_eq!(html_decode("a &amp; b &lt;c&gt; &quot;d&quot; &#39;e&#x27; &eacute;&Eacute;&nbsp;&euro;&hellip;&alpha;&Omega;&sigmaf;"), "a & b <c> \"d\" 'e' éÉ\u{A0}€…αΩς");
        assert_eq!(html_decode("AT&T &unknown; &#xZZ; & &amp"), "AT&T &unknown; &#xZZ; & &amp");
        assert_eq!(html_decode("&#128512;&#0;&#99999999;"), "😀&#0;&#99999999;");
        assert_eq!(html_decode("no entities"), "no entities");
    }

    #[test]
    fn other_helpers() {
        assert_eq!(percent_decode("a%20b%C3%A9%zz%4"), "a bé%zz%4");
        assert_eq!(from_cp1252(&[b'a', 0x80, 0x92, 0xE9, 0x81]), "a€’é\u{81}");
        assert_eq!((num(26.0, 3), num(1.5, 3), num(0.12345, 3), num(-0.0001, 2), num(595.28, 2), num(10.0, 0)), ("26".into(), "1.5".into(), "0.123".into(), "0".into(), "595.28".into(), "10".into()));
    }
}
