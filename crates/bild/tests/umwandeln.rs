//! Umwandeln fremder Bilder, auch beschädigter, und der eigene Prozess.

use std::io::Cursor;
use std::path::PathBuf;

use bild::{Converter, LEN, MAX_FILE, SIDE, decode};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn file(w: u32, h: u32, f: ImageFormat) -> Vec<u8> {
    let img = RgbaImage::from_fn(w, h, |x, _| match x < w / 2 {
        true => Rgba([200, 0, 0, 255]),
        false => Rgba([0, 0, 200, 255]),
    });
    let mut out = Cursor::new(Vec::new());
    let img = DynamicImage::ImageRgba8(img);
    let img = match f {
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(img.into_rgb8()),
        _ => img,
    };
    img.write_to(&mut out, f).unwrap();
    out.into_inner()
}

fn real() -> Converter {
    Converter::new(PathBuf::from(env!("CARGO_BIN_EXE_bild-lesen")))
}

#[test]
fn erlaubte_formate_werden_quadratisch() {
    for f in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
    ] {
        let px = decode(&file(300, 120, f)).unwrap();
        assert_eq!(px.len(), LEN, "{f:?}");
        let last = (SIDE as usize - 1) * 4;
        assert!(px[0] > 150 && px[2] < 60, "{f:?} links rot");
        assert!(px[last] < 60 && px[last + 2] > 150, "{f:?} rechts blau");
    }
}

#[test]
fn anderes_beschaedigtes_und_uebergrosses_ergibt_kein_bild() {
    assert_eq!(decode(b""), None);
    assert_eq!(decode(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), None);
    assert_eq!(decode(b"BM000000000000000000"), None);
    assert_eq!(decode(&file(5000, 1, ImageFormat::Png)), None);
    let good = file(64, 64, ImageFormat::Png);
    assert_eq!(decode(&good[..good.len() / 2]), None);
    // Gibt sehr große Maße an und enthält fast nichts.
    let mut bomb = good.clone();
    bomb[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    assert_eq!(decode(&bomb), None);
}

/// Zufällig veränderte Dateien dürfen scheitern, aber nicht abstürzen.
#[test]
fn veraenderte_dateien_fuehren_nie_zum_absturz() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for f in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
    ] {
        let good = file(40, 30, f);
        for _ in 0..300 {
            let mut bad = good.clone();
            for _ in 0..1 + next() % 8 {
                let i = next() % bad.len();
                bad[i] = next() as u8;
            }
            bad.truncate(1 + next() % (bad.len() * 2));
            let _ = decode(&bad);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn eigener_prozess_liefert_dasselbe_und_ueberlebt_schlechte_bilder() {
    let c = real();
    let good = file(200, 200, ImageFormat::Png);
    let want = decode(&good);
    assert!(want.is_some());
    for _ in 0..3 {
        assert_eq!(c.convert(&good).await, want);
        assert_eq!(c.convert(b"kein Bild").await, None);
    }
    assert_eq!(c.convert(&vec![0; MAX_FILE + 1]).await, None);
    assert_eq!(c.convert(&good).await, want);
}

/// Hängt der Prozess, stirbt er oder antwortet er falsch, gibt es kein Bild,
/// und die App wartet höchstens fünf Sekunden.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn stoerung_im_eigenen_prozess_ergibt_kein_bild() {
    use std::os::unix::fs::PermissionsExt;
    let good = file(20, 20, ImageFormat::Png);
    let dir = std::env::temp_dir().join(format!("bild-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for mode in ["haengt", "stirbt", "falsch"] {
        let script = dir.join(mode);
        let exe = env!("CARGO_BIN_EXE_bild-lesen");
        std::fs::write(
            &script,
            format!("#!/bin/sh\nBILD_TEST={mode} exec '{exe}' \"$@\"\n"),
        )
        .unwrap();
        std::fs::set_permissions(&script, PermissionsExt::from_mode(0o700)).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(Converter::new(script).convert(&good).await, None, "{mode}");
        assert!(t.elapsed().as_secs() < 8, "{mode}");
    }
    let missing = Converter::new(dir.join("fehlt"));
    assert_eq!(missing.convert(&good).await, None);
    std::fs::remove_dir_all(&dir).unwrap();
}
