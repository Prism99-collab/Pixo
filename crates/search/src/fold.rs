//! How the search compares text: lower case, accents gone ("Résumé" is "resume"), one character for one character
//! (so the letters you typed can still be lit up in the original name). And the initials of a name, word starts and
//! CamelCase humps alike ("InvoiceCalc 2026.xlsx" → "ic2x"), so a few capitals find it.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU16, Ordering};
use windows::Win32::Globalization::{GetStringTypeW, NormalizeString, NormalizationD, C3_NONSPACING, CT_CTYPE3};

/// Filled as characters are met (0: not met yet); writes are the same from any thread, so threads share it. It costs
/// no memory until a page of it is touched.
static TABLE: [AtomicU16; 65536] = [const { AtomicU16::new(0) }; 65536];

/// One character, folded. Instant (a table lookup; the first time a non-English character is met, Windows is asked
/// what it's made of).
pub fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let code = c as u32;
    // emoji and other characters beyond the first plane: kept as they are, they have no accent to take off.
    // Korean syllables too: taken apart they'd all fold to their first consonant, and "한" would find "하" and "해".
    if code > 0xFFFF || (0xAC00..=0xD7A3).contains(&code) {
        return c;
    }
    let known = TABLE[code as usize].load(Ordering::Relaxed);
    if known != 0 {
        return char::from_u32(known as u32).unwrap_or(c);
    }
    let lower = c.to_lowercase().next().filter(|l| (*l as u32) <= 0xFFFF).unwrap_or(c);
    let folded = base_of(lower).unwrap_or(lower);
    TABLE[code as usize].store(folded as u16, Ordering::Relaxed);
    folded
}

/// The letter under the accents: the first character of the decomposed form, unless that's itself an accent.
fn base_of(c: char) -> Option<char> {
    let src = [c as u16];
    let mut out = [0u16; 8];
    let n = unsafe { NormalizeString(NormalizationD, &src, Some(&mut out)) };
    if n <= 0 {
        return None;
    }
    let first = char::from_u32(out[0] as u32)?; // (half of a pair: not a character, left alone)
    let mut kind = 0u16;
    unsafe { GetStringTypeW(CT_CTYPE3, &out[..1], &mut kind) }.ok()?;
    (kind & C3_NONSPACING as u16 == 0).then_some(first)
}

/// Folded text, with as many characters as the original. Instant; nothing is copied when the text is already plain
/// lower case.
pub fn fold(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b < 128 && !b.is_ascii_uppercase()) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(s.chars().map(fold_char).collect())
}

/// The first letter of every word and CamelCase hump, folded: "Visual Studio Code" → "vsc", "InvoiceCalc" → "ic".
/// Instant.
pub fn initials(name: &str) -> String {
    let mut out = String::with_capacity(8);
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if c.is_alphanumeric() {
            let start = match prev {
                None => true,
                Some(p) => {
                    !p.is_alphanumeric()
                        || c.is_uppercase() && p.is_lowercase() // camelCase
                        || c.is_numeric() != p.is_numeric() // "file2026": the number starts a word
                }
            };
            if start {
                out.push(fold_char(c));
            }
        }
        prev = Some(c);
    }
    out
}

/// A file's name without its last extension ("report.final.pdf" → "report.final"), as .NET's
/// `Path.GetFileNameWithoutExtension` gives it.
pub(crate) fn stem(name: &str) -> &str {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name);
    match file.rfind('.') {
        Some(dot) => &file[..dot],
        None => file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_and_accents() {
        assert_eq!(fold("Résumé"), "resume");
        assert_eq!(fold("ÀÉÎÕÜ ñ Ç ø"), "aeiou n c ø");
        assert_eq!(fold("already plain 123"), "already plain 123");
        assert!(matches!(fold("already plain 123"), Cow::Borrowed(_)));
        // one character for one character, whatever the script
        for s in ["Ünïcödé", "日本語のファイル", "한국어", "ملف", "a😀b", "İstanbul"] {
            assert_eq!(fold(s).chars().count(), s.chars().count(), "{s}");
        }
        assert_eq!(fold("한국어"), "한국어");
        assert_eq!(fold("a😀B"), "a😀b");
        assert_eq!(fold_char('\u{0301}'), '\u{0301}'); // an accent on its own stays what it is
        assert_eq!((fold_char('É'), fold_char('É')), ('e', 'e')); // (the second time comes from the table)
    }

    #[test]
    fn takes_initials() {
        assert_eq!(initials("Visual Studio Code"), "vsc");
        assert_eq!(initials("InvoiceCalc"), "ic");
        assert_eq!(initials(stem("InvoiceCalc 2026.xlsx")), "ic2");
        assert_eq!(initials("InvoiceCalc 2026.xlsx"), "ic2x");
        assert_eq!(initials("file2026"), "f2");
        assert_eq!(initials("Élan vital"), "ev");
        assert_eq!(initials("  -- "), "");
    }

    #[test]
    fn stems() {
        assert_eq!(stem("report.final.pdf"), "report.final");
        assert_eq!(stem(r"C:\a.b\notes"), "notes");
        assert_eq!(stem(".gitignore"), "");
        assert_eq!(stem("Makefile"), "Makefile");
    }
}
