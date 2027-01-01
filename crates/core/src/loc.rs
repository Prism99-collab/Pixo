//! The notch's languages: English (the source), French and Arabic. A text is looked up by its English wording;
//! anything without a translation stays English. Arabic reads right to left (see `is_rtl`).
//!
//! The words are one sorted table in the program itself (loc_table.rs): nothing is built at startup, a lookup is a
//! binary search, and English never searches at all.

use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};

#[path = "loc_table.rs"]
mod table;

const EN: u8 = 0;
const FR: u8 = 1;
const AR: u8 = 2;

static LANG: AtomicU8 = AtomicU8::new(EN);

/// "fr" or "ar"; anything else is English.
pub fn set_language(code: &str) {
    LANG.store(
        match code {
            "fr" => FR,
            "ar" => AR,
            _ => EN,
        },
        Ordering::Relaxed,
    );
}

/// "en", "fr" or "ar".
pub fn language() -> &'static str {
    match LANG.load(Ordering::Relaxed) {
        FR => "fr",
        AR => "ar",
        _ => "en",
    }
}

/// Arabic: the layout mirrors.
pub fn is_rtl() -> bool {
    LANG.load(Ordering::Relaxed) == AR
}

/// `english` in the language in use (itself when there's no translation). Nothing is allocated.
pub fn tr(english: &str) -> &str {
    find(LANG.load(Ordering::Relaxed), english).unwrap_or(english)
}

/// `tr` as a `String`.
pub fn t(english: &str) -> String {
    tr(english).to_string()
}

/// A text that needs its own wording in one place (a shorter word, another sense): looked up by its key, else as
/// `english` is; English shows `english`.
pub fn tr_key<'a>(key: &str, english: &'a str) -> &'a str {
    find(LANG.load(Ordering::Relaxed), key).unwrap_or_else(|| tr(english))
}

/// `tr_key` as a `String`.
pub fn t_key(key: &str, english: &str) -> String {
    tr_key(key, english).to_string()
}

/// `string.Format(Loc.T(english), args…)`: the translation with `{0}`, `{1}`… filled in. See `format`.
pub fn fmt(english: &str, args: &[&dyn Display]) -> String {
    format(tr(english), args)
}

/// Fills `{0}`, `{1}`… with `args`. `{0:0}` and `{0:0.0}` round a number to that many decimals (what the texts
/// use); anything else between braces is left as written.
pub fn format(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find('}') else { break };
        let inside = &rest[1..close];
        let (index, spec) = inside.split_once(':').unwrap_or((inside, ""));
        match index.parse::<usize>().ok().and_then(|i| args.get(i)) {
            Some(arg) if index.bytes().all(|b| b.is_ascii_digit()) => {
                let text = arg.to_string();
                match text.parse::<f64>() {
                    Ok(number) if !spec.is_empty() => {
                        let decimals = spec.split_once('.').map_or(0, |(_, d)| d.len());
                        // (a half rounds away from zero, as C# does)
                        let scale = 10f64.powi(decimals as i32);
                        out.push_str(&format!("{:.decimals$}", (number * scale).round() / scale));
                    }
                    _ => out.push_str(&text),
                }
            }
            _ => out.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

fn find(lang: u8, key: &str) -> Option<&'static str> {
    if lang == EN {
        return None;
    }
    let row = &table::TABLE[table::TABLE.binary_search_by(|row| row.key().cmp(key)).ok()?];
    let text = row.translation(lang == FR);
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_and_whole() {
        let t = table::TABLE;
        assert!(t.windows(2).all(|w| w[0].key() < w[1].key()), "sorted, no key twice");
        assert_eq!(t.len(), 2220);
        assert_eq!(t.iter().filter(|r| !r.translation(true).is_empty()).count(), 2217);
        assert_eq!(t.iter().filter(|r| !r.translation(false).is_empty()).count(), 2218);
        assert_eq!(find(FR, "Open chat"), Some("Ouvrir le chat"));
        assert_eq!(find(AR, "Open chat"), Some("فتح الدردشة"));
        let hint = "Show Caps Lock, Wi-Fi and power changes";
        assert!(find(FR, hint).unwrap().contains("Verr. Maj"));
        assert!(find(AR, hint).unwrap().contains("Caps Lock"));
        assert_eq!(find(FR, "open"), Some("ouvertes"));
        assert_eq!(find(AR, "Duplicate windows may be skipped"), Some("قد يتم تخطي النوافذ المكررة"));
        assert_eq!(find(FR, "Songs"), Some("Morceaux"));
        assert_eq!(find(AR, "Saving song details…"), Some("جارٍ حفظ تفاصيل الأغنية…"));
    }

    #[test]
    fn looks_up() {
        assert_eq!(find(AR, "Salat times"), Some("مواقيت الصلاة"));
        assert_eq!(find(FR, "Home"), Some("Accueil"));
        assert_eq!(find(AR, "Home"), Some("الرئيسية"));
        assert_eq!(find(EN, "Home"), None);
        assert_eq!(find(FR, "Message to {0} on {1}"), Some("Message à {0} sur {1}"));
        assert_eq!(find(FR, "Pixo couldn’t verify the result."), Some("Pixo n’a pas pu vérifier le résultat."));
        assert_eq!(find(FR, "Exit"), Some("Quitter"));
        assert_eq!(find(FR, "no such text"), None);
        assert_eq!(find(FR, "home"), None, "the case counts");
        // a key one language has and the other doesn't
        assert_eq!((find(FR, "Picker.Clipboard & Files"), find(AR, "Picker.Clipboard & Files")), (Some("Copies et fichiers"), None));
        assert_eq!((find(FR, "Search.AskShort"), find(AR, "Search.AskShort")), (None, Some("اسأل المساعد")));
    }

    #[test]
    fn the_language_in_use() {
        // (the only test that changes it: tests run side by side)
        assert_eq!((language(), is_rtl(), tr("Home"), t_key("Search.AskShort", "Ask AI")), ("en", false, "Home", "Ask AI".to_string()));
        set_language("fr");
        assert_eq!((language(), is_rtl(), t("Home"), tr("not in the table")), ("fr", false, "Accueil".to_string(), "not in the table"));
        assert_eq!(tr_key("Picker.Clipboard & Files", "Clipboard & Files"), "Copies et fichiers");
        assert_eq!(tr_key("Search.AskShort", "Home"), "Accueil", "no key in French: the English text's translation");
        assert_eq!(fmt("{0:0}% left", &[&41.6]), "42 % restant");
        set_language("ar");
        assert_eq!((language(), is_rtl(), tr("Home"), tr_key("Search.AskShort", "Ask AI")), ("ar", true, "الرئيسية", "اسأل المساعد"));
        set_language("de");
        assert_eq!((language(), tr("Home")), ("en", "Home"));
    }

    #[test]
    fn fills_in() {
        assert_eq!(format("Message to {0} on {1}", &[&"Sam", &"WhatsApp"]), "Message to Sam on WhatsApp");
        assert_eq!(format("{1}{0}{1}", &[&1, &"x"]), "x1x");
        assert_eq!(format("{0:0.0} of {1:0} GB", &[&7.25f32, &15.7]), "7.3 of 16 GB");
        assert_eq!(format("{0:0}% left", &[&"soon"]), "soon% left");
        assert_eq!(format("{0} {2} {x} {} {", &[&"a"]), "a {2} {x} {} {");
        assert_eq!(format("no holes", &[]), "no holes");
        assert_eq!(format("é{0}é", &[&"ü"]), "éüé");
    }
}
