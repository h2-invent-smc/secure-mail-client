//! QR-Code fürs Telefon: zeichnen und aus Kamerabildern lesen.
//!
//! Das Bild der Kamera ist fremde Eingabe. Gelesen wird es mit `rqrr`
//! (reines Rust, ohne `unsafe`) in fester Höchstgröße; es
//! zählt nur der Inhalt, den `telefon::identity` erzeugt.

use serde::Serialize;
use telefon::identity;

/// Größte Kante eines Kamerabilds.
const EDGE_MAX: usize = 1280;
const EDGE_MIN: usize = 64;

/// QR-Code als Quadrat aus Feldern, zeilenweise (`1`: dunkel).
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Code {
    pub text: String,
    pub width: usize,
    pub cells: String,
}

pub fn draw(text: &str) -> Option<Code> {
    let c = qrcode::QrCode::new(text).ok()?;
    Some(Code {
        text: text.to_owned(),
        width: c.width(),
        cells: c.to_colors().iter().map(|c| c.select('1', '0')).collect(),
    })
}

/// Sucht im Graustufenbild einen Telefon-Schlüssel.
pub fn read(width: usize, height: usize, gray: &[u8]) -> Option<String> {
    let ok = |e: usize| (EDGE_MIN..=EDGE_MAX).contains(&e);
    if !ok(width) || !ok(height) || gray.len() != width * height {
        return None;
    }
    let mut img =
        rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| gray[y * width + x]);
    img.detect_grids()
        .iter()
        .filter_map(|g| g.decode().ok())
        .map(|(_, t)| t)
        .find(|t| identity::from_text(t).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bild mit dem Code: `scale` Punkte je Feld, Rand, Helligkeiten.
    fn picture(c: &Code, scale: usize, dark: u8, light: u8) -> (usize, Vec<u8>) {
        let edge = (c.width + 8) * scale;
        let cells = c.cells.as_bytes();
        let gray = (0..edge * edge)
            .map(|i| {
                let (x, y) = (i % edge / scale, i / edge / scale);
                let inside = |v: usize| (4..4 + c.width).contains(&v);
                if inside(x) && inside(y) && cells[(y - 4) * c.width + x - 4] == b'1' {
                    dark
                } else {
                    light
                }
            })
            .collect();
        (edge, gray)
    }

    fn text() -> String {
        identity::to_text(&identity::Identity::generate().key()).unwrap()
    }

    #[test]
    fn gezeichnet_und_gelesen() {
        for (scale, dark, light) in [(4, 0, 255), (8, 70, 170)] {
            let t = text();
            let c = draw(&t).unwrap();
            assert_eq!(c.cells.len(), c.width * c.width);
            let (e, g) = picture(&c, scale, dark, light);
            assert_eq!(read(e, e, &g).as_deref(), Some(t.as_str()));
        }
    }

    #[test]
    fn anderer_inhalt_zaehlt_nicht() {
        let (e, g) = picture(&draw("https://example.org").unwrap(), 6, 0, 255);
        assert_eq!(read(e, e, &g), None);
    }

    #[test]
    fn groesse_wird_geprueft() {
        let (e, g) = picture(&draw(&text()).unwrap(), 4, 0, 255);
        assert_eq!(read(e, e - 1, &g), None);
        assert_eq!(read(e + 1, e, &g), None);
        assert_eq!(read(0, 0, &[]), None);
        assert_eq!(read(usize::MAX, 2, &g), None);
        assert_eq!(read(EDGE_MAX + 1, 64, &vec![0; (EDGE_MAX + 1) * 64]), None);
    }

    /// Begrenztes Fuzzing: Beschädigte Bilder und Rauschen führen nie zum
    /// Absturz oder zu einem falschen Schlüssel.
    #[test]
    fn beschaedigte_bilder() {
        let mut n = 7u64;
        let mut next = || {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            (n >> 24) as usize
        };
        let t = text();
        let (e, good) = picture(&draw(&t).unwrap(), 3, 0, 255);
        for round in 0..300 {
            let mut g = good.clone();
            for _ in 0..next() % 6 {
                // Ein Rechteck überschreiben.
                let (x, y) = (next() % e, next() % e);
                let (w, h) = (next() % (e - x), next() % (e - y));
                let v = next() as u8;
                for row in y..y + h {
                    g[row * e + x..row * e + x + w].fill(v);
                }
            }
            if round % 10 == 0 {
                g.iter_mut().for_each(|b| *b = next() as u8);
            }
            if let Some(found) = read(e, e, &g) {
                assert_eq!(found, t);
            }
        }
    }
}
