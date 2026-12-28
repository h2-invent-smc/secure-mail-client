//! Rufnummern aus fremden Quellen: `tel:`-Links (RFC 3966) aus anderen
//! Programmen und Nummern in E-Mails.
//!
//! Der Absender bestimmt Linktext und Ziel. Angezeigt wird deshalb immer die
//! Nummer, die gewählt würde. `*` und `#` sind in fremden Nummern nicht
//! erlaubt: Damit ließe sich beim Anbieter z. B. eine Rufumleitung schalten.

use std::collections::HashSet;

use serde::Serialize;

use crate::sip::{canonical, dialable};

/// Längster angenommener Link.
const MAX_URL: usize = 256;
/// Höchstens so viele Nummern je Nachricht.
pub const MAX_PHONES: usize = 10;
/// Nach E.164 höchstens 15 Ziffern, dazu Spielraum für `00`.
const MAX_DIGITS: usize = 17;
/// Kürzere Zahlen im Text (ohne Link) sind meist keine Rufnummern.
const MIN_DIGITS_TEXT: usize = 5;
const MAX_LABEL: usize = 60;
/// Wörter, nach denen im Text eine Rufnummer steht.
const WORDS: &[&str] = &[
    "telefonnummer",
    "telefon",
    "telephone",
    "tel",
    "phone",
    "mobiltelefon",
    "mobil",
    "mobile",
    "handy",
];

/// Rufnummer aus einer Nachricht.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneLink {
    /// Wird gewählt: Ziffern, ggf. mit führendem `+`.
    pub number: String,
    /// Anzeige derselben Nummer, ggf. mit Trennzeichen.
    pub shown: String,
    /// Linktext, wenn er keine Nummer ist (z. B. „Zentrale“).
    pub text: Option<String>,
}

fn foreign(s: &str) -> Option<String> {
    let n = dialable(s).ok()?;
    let digits = n.bytes().filter(u8::is_ascii_digit).count();
    (!n.contains(['*', '#']) && digits <= MAX_DIGITS).then_some(n)
}

/// Rufnummer eines `tel:`-Links. Parameter (`;ext=` usw.) entfallen.
pub fn parse(url: &str) -> Option<String> {
    let url = url.trim();
    if url.len() > MAX_URL || !url.get(..4)?.eq_ignore_ascii_case("tel:") {
        return None;
    }
    let s = crate::html_view::percent_decode(&url[4..]);
    let s = s.strip_prefix("//").unwrap_or(&s);
    foreign(s.split(';').next()?)
}

fn same(a: &str, b: &str) -> bool {
    canonical(a).is_some_and(|x| canonical(b).is_some_and(|y| x == y))
}

/// Nummern einer Nachricht, ohne Doppelte: zuerst `tel:`-Links der
/// HTML-Fassung, dann „Tel. …“ und `tel:…` im angezeigten Text.
pub fn find(raw: &[u8], html: bool, text: &str) -> Vec<PhoneLink> {
    let mut all = Vec::new();
    if html && let Ok(Some(p)) = crate::html_view::prepare(raw) {
        for l in p.links() {
            let Some(number) = &l.phone else { continue };
            let label = crate::mime::clean_header(&l.text);
            // Zeigt der Linktext eine andere Nummer, wird er weggelassen.
            let (shown, text) = if same(&label, number) {
                (label, None)
            } else if label.is_empty() || label.chars().filter(char::is_ascii_digit).count() > 2 {
                (number.clone(), None)
            } else {
                let t = label.chars().take(MAX_LABEL).collect();
                (number.clone(), Some(t))
            };
            all.push(PhoneLink {
                number: number.clone(),
                shown,
                text,
            });
        }
    }
    for line in text.lines() {
        in_line(line, &mut all);
        if all.len() > 20 * MAX_PHONES {
            break;
        }
    }
    let mut seen = HashSet::new();
    all.retain(|p| canonical(&p.number).is_some_and(|c| seen.insert(c)));
    all.truncate(MAX_PHONES);
    all
}

/// Nummern nach einem Wort aus [`WORDS`] in einer Zeile.
fn in_line(line: &str, out: &mut Vec<PhoneLink>) {
    let mut rest = line;
    while let Some(start) = rest.find(char::is_alphabetic) {
        let word = &rest[start..];
        let end = word
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(word.len());
        rest = &word[end..];
        if !WORDS.iter().any(|w| word[..end].eq_ignore_ascii_case(w)) {
            continue;
        }
        let after = rest.trim_start_matches(['.', ':', ' ', '\u{a0}', '\t']);
        if let Some(shown) = leading_number(after)
            && let Some(number) = foreign(shown)
            && number.bytes().filter(u8::is_ascii_digit).count() >= MIN_DIGITS_TEXT
        {
            out.push(PhoneLink {
                number,
                shown: crate::mime::clean_header(shown),
                text: None,
            });
        }
    }
}

/// Rufnummer am Anfang: bis zum ersten fremden Zeichen, doppelten
/// Leerzeichen oder „ / “ (dort beginnt oft eine zweite Nummer).
fn leading_number(s: &str) -> Option<&str> {
    let allowed = |c: char| {
        c.is_ascii_digit()
            || matches!(
                c,
                ' ' | '\u{a0}' | '\u{202f}' | '-' | '\u{2010}'
                    ..='\u{2013}' | '/' | '.' | '(' | ')' | '+' | '*' | '#'
            )
    };
    let mut end = s.find(|c| !allowed(c)).unwrap_or(s.len());
    for stop in ["  ", " / "] {
        end = s[..end].find(stop).unwrap_or(end);
    }
    // Ein zweites `+` beginnt eine neue Nummer.
    if let Some(i) = s[..end].char_indices().skip(1).find(|(_, c)| *c == '+') {
        end = i.0;
    }
    let n = s[..end]
        .trim_end_matches(|c: char| !(c.is_ascii_digit() || matches!(c, '*' | '#')))
        .trim_start();
    (!n.is_empty()).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Vec<String> {
        find(b"", false, t).into_iter().map(|p| p.number).collect()
    }

    fn html(h: &str) -> Vec<PhoneLink> {
        let raw = format!("From: a@example.org\r\nContent-Type: text/html\r\n\r\n{h}\r\n");
        find(raw.as_bytes(), true, "")
    }

    #[test]
    fn links_lesen() {
        for (url, n) in [
            ("tel:+4930123456", "+4930123456"),
            ("TEL:+49-30-123456", "+4930123456"),
            ("tel://030/123456", "030123456"),
            ("tel:%2B49%2030%20123456", "+4930123456"),
            (
                "tel:+4930123456;ext=12;phone-context=example.org",
                "+4930123456",
            ),
            ("tel:110", "110"),
        ] {
            assert_eq!(parse(url).as_deref(), Some(n), "{url}");
        }
    }

    /// Steuercodes (Rufumleitung), andere Schemata und Unsinn werden nie
    /// gewählt.
    #[test]
    fn gefaehrliche_links() {
        let long = format!("tel:{}", "1".repeat(300));
        for url in [
            "tel:**21*0900123456%23",
            "tel:*%2306%23",
            "tel:#31#030123456",
            "tel:",
            "tel:;ext=1",
            "tel:+",
            "tel:sip:eve@example.com",
            "tel:030123456@example.com",
            "tel:030%0D%0AINVITE",
            "tel:123456789012345678",
            "mailto:a@example.org",
            "030123456",
            "te",
            "täl:1",
            long.as_str(),
        ] {
            assert_eq!(parse(url), None, "{url}");
        }
    }

    #[test]
    fn links_der_html_fassung() {
        let l = html(
            "<a href=\"tel:+4930123456\">030 / 12 34 56</a> <a href='tel:+4930777777'>Zentrale</a>\
             <a href=\"tel:030777777\">doppelt</a> <a href=\"tel:*21*1#\">Code</a> <a href=\"https://example.org\">x</a>",
        );
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].number.as_str(), l[0].shown.as_str(), &l[0].text),
            ("+4930123456", "030 / 12 34 56", &None)
        );
        assert_eq!(l[1].shown, "+4930777777");
        assert_eq!(l[1].text.as_deref(), Some("Zentrale"));
        // Der Linktext täuscht eine andere Nummer vor: nur das Ziel zählt.
        let l = html("<a href=\"tel:0900123456\">Ruf 030 123456 an</a>");
        assert_eq!((l[0].shown.as_str(), &l[0].text), ("0900123456", &None));
    }

    #[test]
    fn nummern_im_text() {
        assert_eq!(
            text("Alice Beispiel\nTel.: +49 (0)30 123-456\nFax: 030 999999\nMobil 0171/5550144"),
            ["+4930123456", "01715550144"]
        );
        assert_eq!(text("tel:+4930123456, Tel 030 123456"), ["+4930123456"]);
        assert_eq!(text("Telefon: 030 123456 / 030 777777"), ["030123456"]);
        assert_eq!(text("Tel. 030 123456."), ["030123456"]);
        for none in [
            "Hotel 12345678",
            "Tel. 12",
            "Das Telefon klingelt am 28.12.2026",
            "Rechnung 4711 08154711",
            "Tel.: *21*0900123456#",
            "Handy",
        ] {
            assert!(text(none).is_empty(), "{none}");
        }
        assert_eq!(text(&"Tel. 030 123456\n".repeat(5000)).len(), 1);
        let many: String = (0..500)
            .map(|i| format!("Tel. 030 {}\n", 100_000 + i))
            .collect();
        assert_eq!(text(&many).len(), MAX_PHONES);
    }

    /// Beliebige Eingaben: kein Absturz, nur wählbare Ergebnisse.
    #[test]
    fn beliebige_eingaben() {
        let alphabet: Vec<char> = "tel:Tel. Handy+*#%/()-0123456789;äß\u{a0}\u{202e}\n<>\""
            .chars()
            .collect();
        let mut x = 0x1234_5678_u32;
        for _ in 0..20_000 {
            let s: String = (0..24)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    alphabet[x as usize % alphabet.len()]
                })
                .collect();
            let found = text(&format!("Tel. {s}"))
                .into_iter()
                .chain(parse(&format!("tel:{s}")));
            for n in found {
                let d = n.strip_prefix('+').unwrap_or(&n);
                assert!(
                    !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()),
                    "{s}: {n}"
                );
            }
        }
    }
}
