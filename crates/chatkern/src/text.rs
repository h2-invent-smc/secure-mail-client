//! Fremde Texte für die Anzeige: Namen einzeilig, Nachrichten mit Zeilen, alles
//! ohne Steuerzeichen und ohne Zeichen, die die Schreibrichtung umkehren.

/// Längste angezeigte Nachricht; die Spezifikation erlaubt je Ereignis 64 KiB.
pub(crate) const MAX_BODY: usize = 20_000;
const MAX_NAME: usize = 100;
const MAX_PREVIEW: usize = 200;

fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
    )
}

fn cut(s: String, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

fn line(s: &str, max: usize) -> String {
    // Kürzen, bevor eine lange Eingabe ganz durchlaufen wird.
    let head: String = s.chars().take(max * 4).filter(|c| !hidden(*c)).collect();
    let words: Vec<&str> = head
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    cut(words.join(" "), max)
}

pub(crate) fn name(s: &str) -> String {
    line(s, MAX_NAME)
}

pub(crate) fn preview(s: &str) -> String {
    line(s, MAX_PREVIEW)
}

/// Stück eines Ausschnitts: Leerraum am Rand bleibt stehen.
pub(crate) fn piece(s: &str) -> String {
    clean(s)
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect()
}

pub(crate) fn body(s: &str) -> String {
    cut(clean(s), MAX_BODY)
}

/// Höchstens [`MAX_BODY`] Zeichen und eines, an dem man die Kürzung erkennt.
pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !hidden(*c) && (!c.is_control() || matches!(c, '\n' | '\t')))
        .take(MAX_BODY + 1)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namen_sind_einzeilig_und_ohne_richtungswechsel() {
        assert_eq!(name(" Er\u{202e}ika\n\u{0}Muster "), "Erika Muster");
        assert_eq!(name(&"a".repeat(500)).chars().count(), MAX_NAME + 1);
        // Verbinder in Emojis bleiben erhalten.
        assert_eq!(name("👩\u{200d}💻"), "👩\u{200d}💻");
    }

    #[test]
    fn nachrichten_behalten_zeilen_und_haben_eine_grenze() {
        assert_eq!(body("a\r\nb\u{7}\tc\u{2066}"), "a\nb\tc");
        assert_eq!(body(&"ä".repeat(90_000)).chars().count(), MAX_BODY + 1);
        assert_eq!(preview("a\n\nb"), "a b");
    }
}
