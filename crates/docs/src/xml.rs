//! The little XML the Office formats and news feeds need: escaping, and a reader that hands out one piece at a time
//! (a tag opening, a tag closing, some text). It never fails: a broken file gives what could be read. Nothing is
//! expanded (no DTD entities), nothing recurses, so a hostile file costs no more than its size.

use crate::text::html_decode;

/// Text made safe inside XML (in an element or an attribute): `& < > " '`.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// `&lt;`, `&#233;`… back into characters. (The HTML names are understood too: feeds use them.)
pub fn unescape(s: &str) -> String {
    html_decode(s)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    /// `<name attrs>`; `empty` for `<name/>` (no `End` follows).
    Start { name: &'a str, attrs: &'a str, empty: bool },
    End { name: &'a str },
    /// Text between tags, entities decoded (CDATA as it is).
    Text(String),
}

/// A name without its prefix: `w:p` → `p`.
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

/// The value of the attribute called `name` (its whole name, prefix included).
pub fn attr(attrs: &str, name: &str) -> Option<String> {
    find_attr(attrs, |n| n == name)
}

/// The value of the attribute whose name without prefix is `name` (`r:id` for "id").
pub fn attr_local(attrs: &str, name: &str) -> Option<String> {
    find_attr(attrs, |n| local(n) == name)
}

fn find_attr(attrs: &str, want: impl Fn(&str) -> bool) -> Option<String> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|&q| q == '"' || q == '\'')?;
        let close = after[1..].find(quote)?;
        if want(name) {
            return Some(unescape(&after[1..1 + close]));
        }
        rest = &after[close + 2..];
    }
}

/// Reads a document piece by piece. Comments, processing instructions and the DOCTYPE are skipped.
pub struct Reader<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Reader<'a> {
    pub fn new(s: &'a str) -> Self {
        Reader { s: s.strip_prefix('\u{FEFF}').unwrap_or(s), i: 0 }
    }

    /// Skips to just after `end`, or to the end of the document.
    fn skip_past(&mut self, end: &str) {
        self.i = self.s[self.i..].find(end).map_or(self.s.len(), |at| self.i + at + end.len());
    }
}

impl<'a> Iterator for Reader<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = &self.s[self.i..];
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.i += end;
                return Some(Token::Text(unescape(&rest[..end])));
            }
            if rest.starts_with("<!--") {
                self.skip_past("-->");
            } else if let Some(data) = rest.strip_prefix("<![CDATA[") {
                let end = data.find("]]>").unwrap_or(data.len());
                self.i += 9 + end;
                self.skip_past(">");
                if end > 0 {
                    return Some(Token::Text(data[..end].to_string()));
                }
            } else if rest.starts_with("<?") {
                self.skip_past("?>");
            } else if rest.starts_with("<!") {
                // a DOCTYPE, which may hold `[ … ]` with its own `>` inside
                let mut depth = 0i32;
                let end = rest.char_indices().find(|&(_, c)| {
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                    c == '>' && depth <= 0
                });
                self.i += end.map_or(rest.len(), |(at, _)| at + 1);
            } else {
                // a tag: to its `>`, not one inside a quoted value
                let mut quote = None;
                let close = rest.char_indices().skip(1).find(|&(_, c)| {
                    match quote {
                        Some(q) if c == q => quote = None,
                        None if c == '"' || c == '\'' => quote = Some(c),
                        _ => {}
                    }
                    c == '>' && quote.is_none()
                });
                let Some((close, _)) = close else {
                    // cut short: what's left is taken as text
                    self.i = self.s.len();
                    return Some(Token::Text(unescape(rest)));
                };
                self.i += close + 1;
                let inside = &rest[1..close];
                if let Some(name) = inside.strip_prefix('/') {
                    return Some(Token::End { name: name.trim() });
                }
                let (inside, empty) = match inside.strip_suffix('/') {
                    Some(i) => (i, true),
                    None => (inside, false),
                };
                let split = inside.find(|c: char| c.is_whitespace()).unwrap_or(inside.len());
                return Some(Token::Start { name: &inside[..split], attrs: inside[split..].trim(), empty });
            }
        }
    }
}

/// A strict check for the tests: one root, every tag closed in order, attributes quoted, no stray `&` or `<`.
#[cfg(test)]
pub(crate) fn well_formed(s: &str) -> Result<(), String> {
    let mut stack: Vec<&str> = Vec::new();
    let mut roots = 0;
    let bad_amp = |t: &str| t.match_indices('&').any(|(i, _)| !t[i..].chars().take(12).any(|c| c == ';'));
    let body = match s.strip_prefix("<?xml") {
        Some(r) => &r[r.find("?>").ok_or("the declaration isn't closed")? + 2..],
        None => s,
    };
    let mut i = 0;
    while i < body.len() {
        let rest = &body[i..];
        if let Some(tag) = rest.strip_prefix('<') {
            let close = tag.find('>').ok_or("a tag isn't closed")?;
            let inside = &tag[..close];
            if inside.contains('<') {
                return Err(format!("`<` inside a tag: {inside}"));
            }
            i += close + 2;
            if let Some(name) = inside.strip_prefix('/') {
                match stack.pop() {
                    Some(open) if open == name => {}
                    open => return Err(format!("</{name}> closes {open:?}")),
                }
            } else if !inside.starts_with('!') && !inside.starts_with('?') {
                let (inside, empty) = inside.strip_suffix('/').map_or((inside, false), |x| (x, true));
                let split = inside.find(' ').unwrap_or(inside.len());
                let (name, attrs) = (&inside[..split], &inside[split..]);
                if name.is_empty() || attrs.matches('"').count() % 2 != 0 || attrs.replace("=\"", "").contains('=') && !attrs.contains("=\"") || bad_amp(attrs) {
                    return Err(format!("bad tag <{inside}>"));
                }
                if stack.is_empty() {
                    roots += 1;
                }
                if !empty {
                    stack.push(name);
                }
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let text = &rest[..end];
            if bad_amp(text) || (stack.is_empty() && !text.trim().is_empty()) {
                return Err(format!("bad text: {}", crate::text::prefix(text, 40)));
            }
            i += end;
        }
    }
    match (stack.last(), roots) {
        (None, 1) => Ok(()),
        (Some(open), _) => Err(format!("<{open}> is never closed")),
        (None, n) => Err(format!("{n} roots")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_back() {
        let raw = "a<b> & \"c\" 'd' é";
        assert_eq!(escape(raw), "a&lt;b&gt; &amp; &quot;c&quot; &apos;d&apos; é");
        assert_eq!(unescape(&escape(raw)), raw);
        assert_eq!(unescape("&#65;&#x42;&bogus;"), "AB&bogus;");
    }

    #[test]
    fn reads_piece_by_piece() {
        let xml = "\u{FEFF}<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><!-- c --><w:doc xmlns:w=\"u\"><w:p w:id='1' r:id=\"rId&amp;2\">Hi &amp; <b/>bye</w:p><![CDATA[<raw>&amp;]]></w:doc>";
        let got: Vec<Token> = Reader::new(xml).collect();
        assert_eq!(
            got,
            vec![
                Token::Start { name: "w:doc", attrs: "xmlns:w=\"u\"", empty: false },
                Token::Start { name: "w:p", attrs: "w:id='1' r:id=\"rId&amp;2\"", empty: false },
                Token::Text("Hi & ".into()),
                Token::Start { name: "b", attrs: "", empty: true },
                Token::Text("bye".into()),
                Token::End { name: "w:p" },
                Token::Text("<raw>&amp;".into()),
                Token::End { name: "w:doc" },
            ]
        );
        assert_eq!((local("w:p"), local("p")), ("p", "p"));
        let attrs = "w:id='1' r:id=\"rId&amp;2\" t = \"a>b\"";
        assert_eq!((attr(attrs, "w:id"), attr_local(attrs, "id"), attr(attrs, "r:id"), attr(attrs, "t"), attr(attrs, "x")), (Some("1".into()), Some("1".into()), Some("rId&2".into()), Some("a>b".into()), None));
    }

    #[test]
    fn broken_input_never_panics() {
        for bad in ["<", "<a", "<a b=\"", "</", "<!--", "<![CDATA[", "<?", "<!DOCTYPE [", "a<b>c</d>&", "<a b='>'>", "\u{FEFF}", "<a/><<>>", "<é>ü</é>"] {
            let n = Reader::new(bad).count();
            assert!(n <= bad.len() + 1, "{bad}");
        }
        assert_eq!(Reader::new("<a t=\"x>y\">z").collect::<Vec<_>>(), vec![Token::Start { name: "a", attrs: "t=\"x>y\"", empty: false }, Token::Text("z".into())]);
        assert_eq!(attr("a=b c=\"d\"", "c"), None, "an unquoted value ends the search");
    }

    #[test]
    fn the_strict_check() {
        assert!(well_formed("<?xml version=\"1.0\"?><a x=\"1\"><b/>t &amp; u</a>").is_ok());
        for bad in ["<a><b></a></b>", "<a>", "<a/><b/>", "<a>&</a>", "<a x=1/>", "<a x=\"1/>", "text", "<a></a>x"] {
            assert!(well_formed(bad).is_err(), "{bad}");
        }
    }
}
