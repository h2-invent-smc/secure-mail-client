//! Umwandeln fremder Bilder und PDF, auch beschädigter, und der eigene Prozess.

use std::io::Cursor;
use std::path::PathBuf;

use bild::{Converter, Job, MAX_AVATAR, MAX_OUT, SIDE, decode};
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

const FIT: Job = Job::Fit {
    width: 100,
    height: 100,
    page: 0,
};

/// Zwei Seiten, 200 × 100 Punkte: links ein rotes Feld, sonst weiß.
fn pdf() -> Vec<u8> {
    let draw = "1 0 0 rg 0 0 100 100 re f";
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R>>";
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        "<</Type/Pages/Kids[3 0 R 5 0 R]/Count 2>>".to_owned(),
        page.to_owned(),
        format!("<</Length {}>>stream\n{draw}\nendstream", draw.len()),
        page.to_owned(),
    ];
    let mut out = "%PDF-1.4\n".to_owned();
    let mut at = Vec::new();
    for (n, o) in objects.iter().enumerate() {
        at.push(out.len());
        out += &format!("{} 0 obj{o}endobj\n", n + 1);
    }
    let xref = out.len();
    out += "xref\n0 6\n0000000000 65535 f \n";
    for a in at {
        out += &format!("{a:010} 00000 n \n");
    }
    out += &format!("trailer<</Size 6/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF");
    out.into_bytes()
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
        let px = decode(&file(300, 120, f), Job::Avatar).unwrap();
        assert_eq!((px.width, px.height, px.pages), (SIDE, SIDE, 1), "{f:?}");
        let px = px.data;
        let last = (SIDE as usize - 1) * 4;
        assert!(px[0] > 150 && px[2] < 60, "{f:?} links rot");
        assert!(px[last] < 60 && px[last + 2] > 150, "{f:?} rechts blau");
    }
}

#[test]
fn anderes_beschaedigtes_und_uebergrosses_ergibt_kein_bild() {
    assert_eq!(decode(b"", Job::Avatar), None);
    assert_eq!(
        decode(b"<svg xmlns='http://www.w3.org/2000/svg'/>", Job::Avatar),
        None
    );
    assert_eq!(decode(b"BM000000000000000000", Job::Avatar), None);
    assert_eq!(decode(&file(5000, 1, ImageFormat::Png), Job::Avatar), None);
    let good = file(64, 64, ImageFormat::Png);
    assert_eq!(decode(&good[..good.len() / 2], Job::Avatar), None);
    // Gibt sehr große Maße an und enthält fast nichts.
    let mut bomb = good.clone();
    bomb[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    assert_eq!(decode(&bomb, Job::Avatar), None);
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
            let _ = decode(&bad, Job::Avatar);
            let _ = decode(&bad, FIT);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn eigener_prozess_liefert_dasselbe_und_ueberlebt_schlechte_bilder() {
    let c = real();
    let good = file(200, 200, ImageFormat::Png);
    let want = decode(&good, FIT);
    assert!(want.is_some());
    for _ in 0..3 {
        assert_eq!(c.convert(&good, FIT).await, want);
        assert_eq!(c.convert(b"kein Bild", FIT).await, None);
    }
    assert_eq!(c.convert(&vec![0; MAX_AVATAR + 1], Job::Avatar).await, None);
    assert_eq!(c.convert(&good, FIT).await, want);
}

/// Hängt der Prozess, stirbt er oder antwortet er falsch, gibt es kein Bild,
/// und die App wartet höchstens 20 Sekunden.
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
        assert_eq!(
            Converter::new(script).convert(&good, FIT).await,
            None,
            "{mode}"
        );
        assert!(t.elapsed().as_secs() < 25, "{mode}");
    }
    let missing = Converter::new(dir.join("fehlt"));
    assert_eq!(missing.convert(&good, FIT).await, None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bilder_behalten_ihr_verhaeltnis_und_wachsen_nicht() {
    let p = decode(&file(400, 200, ImageFormat::Jpeg), FIT).unwrap();
    assert_eq!((p.width, p.height, p.pages), (100, 50, 1));
    assert_eq!(p.full, (400, 200));
    let j = decode(&bild::jpeg(&p).unwrap(), FIT).unwrap();
    assert_eq!((j.width, j.height), (100, 50));
    let p = decode(&file(40, 20, ImageFormat::Png), FIT).unwrap();
    assert_eq!((p.width, p.height), (40, 20));
}

/// Das Foto steht liegend in der Datei, mit dem Hinweis „um 90° drehen“.
#[test]
fn fotos_stehen_aufrecht() {
    let jpeg = file(40, 20, ImageFormat::Jpeg);
    let exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut turned = jpeg[..2].to_vec();
    turned.extend([0xff, 0xe1, 0, exif.len() as u8 + 2]);
    turned.extend(exif);
    turned.extend(&jpeg[2..]);
    let p = decode(&turned, FIT).unwrap();
    assert_eq!((p.width, p.height), (20, 40));
    assert!(p.data[0] > 150, "oben rot");
}

#[test]
fn pdf_seiten_werden_bilder() {
    let file = pdf();
    for page in 0..2 {
        let job = Job::Fit {
            width: 400,
            height: 400,
            page,
        };
        let p = decode(&file, job).unwrap();
        assert_eq!((p.width, p.height, p.pages), (400, 200, 2));
        assert_eq!(p.data[..4], [255, 0, 0, 255]);
        assert_eq!(p.data[p.data.len() - 4..], [255; 4]);
    }
    let job = Job::Fit {
        width: 400,
        height: 400,
        page: 2,
    };
    assert_eq!(decode(&file, job), None, "diese Seite gibt es nicht");
    assert_eq!(decode(&file, Job::Avatar), None);
    assert_eq!(decode(b"%PDF-1.7 kaputt", FIT), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn eigener_prozess_liest_pdf_und_begrenzt_die_groesse() {
    let c = real();
    let job = Job::Fit {
        width: 100_000,
        height: 100_000,
        page: 1,
    };
    let p = c.convert(&pdf(), job).await.unwrap();
    assert_eq!((p.width, p.height, p.pages), (MAX_OUT, MAX_OUT / 2, 2));
    // Beschädigte Dateien beenden höchstens den Prozess, nicht die App.
    let good = pdf();
    for n in 0..40 {
        let mut bad = good.clone();
        let at = (n * 7919) % bad.len();
        bad[at] ^= 0x55;
        let _ = c.convert(&bad, FIT).await;
    }
    assert!(c.convert(&good, FIT).await.is_some());
}

/// Eine PDF-Datei von wenigen Kilobyte, deren Bild entpackt 4 GB füllt.
fn bomb() -> Vec<u8> {
    use std::io::Write;
    const BLOCK: usize = 16 << 20;
    let zeros = vec![0; BLOCK];
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&zeros).unwrap();
    z.flush().unwrap();
    let first = z.get_ref().len();
    z.write_all(&zeros).unwrap();
    z.flush().unwrap();
    // Jeder weitere Block sieht aus wie der zweite.
    let block = z.get_ref()[first..].to_vec();
    let mut data = z.get_ref().clone();
    for _ in 0..254 {
        data.extend(&block);
    }
    let draw = "200 0 0 100 0 0 cm /B Do";
    let mut out = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<</XObject<</B 5 0 R>>>>>>endobj\n".to_vec();
    out.extend(
        format!(
            "4 0 obj<</Length {}>>stream\n{draw}\nendstream endobj\n",
            draw.len()
        )
        .bytes(),
    );
    out.extend(format!("5 0 obj<</Type/XObject/Subtype/Image/Width 65536/Height 65536/ColorSpace/DeviceGray/BitsPerComponent 8/Filter/FlateDecode/Length {}>>stream\n", data.len()).bytes());
    out.extend(data);
    out.extend(b"\nendstream endobj\ntrailer<</Size 6/Root 1 0 R>>\n%%EOF");
    out
}

/// Höchster Speicherbedarf eines laufenden Prozesses in Bytes.
#[cfg(target_os = "linux")]
fn peak(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[tokio::test(flavor = "multi_thread")]
async fn gepackte_bombe_beendet_nur_den_eigenen_prozess() {
    let c = real();
    let bomb = bomb();
    assert!(bomb.len() < bild::MAX_FILE, "{}", bomb.len());
    assert_eq!(c.convert(&bomb, FIT).await, None);
    let good = file(20, 20, ImageFormat::Png);
    assert!(c.convert(&good, FIT).await.is_some());
}

/// Gemessen: Der Prozess endet an der Grenze, statt weiter zu wachsen.
#[cfg(target_os = "linux")]
#[test]
fn speicher_bleibt_unter_der_grenze() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let bomb = bomb();
    let mut p = Command::new(env!("CARGO_BIN_EXE_bild-lesen"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut i = p.stdin.take().unwrap();
    for n in [100u32, 100, 0, bomb.len() as u32] {
        i.write_all(&n.to_le_bytes()).unwrap();
    }
    i.write_all(&bomb).unwrap();
    i.flush().unwrap();
    let (mut most, start) = (0, std::time::Instant::now());
    let end = loop {
        most = most.max(peak(p.id()).unwrap_or(0));
        if let Some(e) = p.try_wait().unwrap() {
            break e;
        }
        assert!(start.elapsed().as_secs() < 60, "{most}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    println!("höchstens {} MB, {end}", most / 1_000_000);
    assert!(!end.success());
    let mut out = Vec::new();
    p.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    assert!(out.is_empty());
    assert!(most < bild::MAX_MEMORY as u64 + 100_000_000, "{most}");
}
