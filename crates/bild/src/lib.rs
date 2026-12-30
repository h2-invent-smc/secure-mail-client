//! Fremde Bilder und PDF sicher anzeigen (#215).
//!
//! Ein eigener Prozess liest die Datei und gibt nur Bildpunkte zurück. Stürzt er ab, hängt er oder antwortet er falsch, beendet ihn die App
//! und zeigt kein Bild. Sein Arbeitsspeicher ist begrenzt ([`MAX_MEMORY`]). Die Oberfläche erhält nie die Originaldatei.
//!
//! Der Prozess ist die App selbst mit [`ARG`]. Er bekommt nur die Datei, keine
//! Schlüssel und keine Pfade. Er läuft mit den Rechten des Nutzers; eine
//! Abschottung durch das Betriebssystem ist er nicht.

#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

/// Mit diesem Argument gestartet, wandelt die App nur Dateien um ([`worker`]).
pub const ARG: &str = "--bild-lesen";
/// Kantenlänge eines Profilbilds in Bildpunkten.
pub const SIDE: u32 = 96;
/// Größte Kante eines Ergebnisses.
pub const MAX_OUT: u32 = 2400;
/// Größte angenommene Datei für ein Profilbild.
pub const MAX_AVATAR: usize = 5 * 1024 * 1024;
/// Größte angenommene Datei.
pub const MAX_FILE: usize = 50 * 1024 * 1024;

/// So viel Arbeitsspeicher darf der eigene Prozess belegen. Reicht das nicht,
/// endet er, und es gibt kein Bild.
pub const MAX_MEMORY: usize = 1024 * 1024 * 1024;

/// Zählt mit; eine Grenze setzt nur [`worker`]. Die App selbst hat keine.
#[global_allocator]
static MEMORY: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

/// Was aus der Datei werden soll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Profilbild: [`SIDE`] im Quadrat, zugeschnitten.
    Avatar,
    /// Ganzes Bild oder Seite einer PDF-Datei (ab 0), höchstens so groß.
    /// Bilder werden nicht vergrößert, Seiten füllen den Platz.
    Fit { width: u32, height: u32, page: u32 },
}

/// Ergebnis: RGBA, Zeile für Zeile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Seiten der PDF-Datei; bei Bildern 1.
    pub pages: u32,
    /// Maße des Originals.
    pub full: (u32, u32),
    pub data: Vec<u8>,
}

impl Pixels {
    fn valid(&self) -> bool {
        let edge = 1..=MAX_OUT;
        edge.contains(&self.width) && edge.contains(&self.height) && self.pages > 0
    }

    fn len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

impl Job {
    fn max_file(self) -> usize {
        match self {
            Job::Avatar => MAX_AVATAR,
            Job::Fit { .. } => MAX_FILE,
        }
    }

    fn timeout(self) -> Duration {
        Duration::from_secs(match self {
            Job::Avatar => 5,
            Job::Fit { .. } => 20,
        })
    }

    fn to_bytes(self) -> [u8; 12] {
        let (w, h, p) = match self {
            Job::Avatar => (0, 0, 0),
            Job::Fit {
                width,
                height,
                page,
            } => (width.clamp(1, MAX_OUT), height.clamp(1, MAX_OUT), page),
        };
        three(w, h, p)
    }

    fn from_bytes(b: [u8; 12]) -> Job {
        match numbers(b) {
            (0, ..) => Job::Avatar,
            (width, height, page) => Job::Fit {
                width: width.min(MAX_OUT),
                height: height.clamp(1, MAX_OUT),
                page,
            },
        }
    }
}

fn three(a: u32, b: u32, c: u32) -> [u8; 12] {
    let mut out = [0; 12];
    for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip([a, b, c]) {
        o.copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn numbers(b: [u8; 12]) -> (u32, u32, u32) {
    let [a0, a1, a2, a3, b0, b1, b2, b3, c0, c1, c2, c3] = b;
    (
        u32::from_le_bytes([a0, a1, a2, a3]),
        u32::from_le_bytes([b0, b1, b2, b3]),
        u32::from_le_bytes([c0, c1, c2, c3]),
    )
}

/// Wandelt eine Datei um. Das Format bestimmt der Inhalt. `None`: kein
/// erlaubtes, ein beschädigtes oder ein zu großes Bild.
pub fn decode(file: &[u8], job: Job) -> Option<Pixels> {
    if file.len() > job.max_file() {
        return None;
    }
    let out = match job {
        Job::Avatar => {
            // Profilbilder sind klein; größere Maße sind ein Angriff.
            let img = picture(file, 4_096, 96 * 1024 * 1024)?;
            let full = (img.width(), img.height());
            pixels(img.resize_to_fill(SIDE, SIDE, FilterType::Triangle), full)
        }
        Job::Fit {
            width,
            height,
            page,
        } => {
            if file.starts_with(b"%PDF-") {
                sheet(file, width, height, page)?
            } else {
                let img = picture(file, 16_384, 512 * 1024 * 1024)?;
                let full = (img.width(), img.height());
                let small = img.width() <= width && img.height() <= height;
                pixels(
                    if small {
                        img
                    } else {
                        img.resize(width, height, FilterType::Triangle)
                    },
                    full,
                )
            }
        }
    };
    (out.valid() && out.data.len() == out.len()).then_some(out)
}

fn pixels(img: DynamicImage, full: (u32, u32)) -> Pixels {
    let img = img.into_rgba8();
    Pixels {
        width: img.width(),
        height: img.height(),
        pages: 1,
        full,
        data: img.into_raw(),
    }
}

fn picture(file: &[u8], edge: u32, alloc: u64) -> Option<DynamicImage> {
    let format = image::guess_format(file).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    let mut r = ImageReader::with_format(Cursor::new(file), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(edge);
    limits.max_image_height = Some(edge);
    limits.max_alloc = Some(alloc);
    r.limits(limits);
    let mut d = r.into_decoder().ok()?;
    // Fotos vom Telefon stehen oft gedreht in der Datei.
    let turn = d.orientation().ok();
    let mut img = DynamicImage::from_decoder(d).ok()?;
    if let Some(t) = turn {
        img.apply_orientation(t);
    }
    Some(img)
}

/// Eine Seite einer PDF-Datei. Skripte, Formulare und Links führt der Renderer
/// nicht aus; Netz und Dateien nutzt er nicht.
fn sheet(file: &[u8], width: u32, height: u32, page: u32) -> Option<Pixels> {
    let pdf = Pdf::new(file.to_vec()).ok()?;
    let pages = u32::try_from(pdf.pages().len()).ok()?;
    let p = pdf.pages().get(page as usize)?;
    let (w, h) = p.render_dimensions();
    if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
        return None;
    }
    let scale = (width as f32 / w).min(height as f32 / h);
    let out = hayro::render(
        p,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    Some(Pixels {
        width: out.width().into(),
        height: out.height().into(),
        pages,
        full: (w as u32, h as u32),
        // Auf weißem Grund deckt jeder Punkt; Alpha ist überall 255.
        data: out.data_as_u8_slice().to_vec(),
    })
}

/// Bildpunkte als JPEG, z. B. für die Vorschau beim Senden. Durchsichtiges
/// wird weiß.
pub fn jpeg(p: &Pixels) -> Option<Vec<u8>> {
    if !p.valid() || p.data.len() != p.len() {
        return None;
    }
    let (px, _) = p.data.as_chunks::<4>();
    let rgb: Vec<u8> = px
        .iter()
        .flat_map(|[r, g, b, a]| {
            let a = u16::from(*a);
            // Höchstens 255, passt also immer.
            [*r, *g, *b].map(|c| ((u16::from(c) * a + 255 * (255 - a)) / 255) as u8)
        })
        .collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode(&rgb, p.width, p.height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

/// Hauptprogramm des eigenen Prozesses: liest Aufträge von der Standardeingabe
/// ([`Job`], Länge, Datei), antwortet mit `1`, Maßen und Bildpunkten oder mit
/// `0`. Endet mit der Eingabe.
pub fn worker() {
    if MEMORY.set_limit(MAX_MEMORY).is_err() {
        return;
    }
    let (mut i, mut o) = (std::io::stdin().lock(), std::io::stdout().lock());
    loop {
        let (mut job, mut len) = ([0u8; 12], [0u8; 4]);
        if i.read_exact(&mut job).is_err() || i.read_exact(&mut len).is_err() {
            return;
        }
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_FILE {
            return;
        }
        let mut file = vec![0; len];
        if i.read_exact(&mut file).is_err() {
            return;
        }
        let r = match decode(&file, Job::from_bytes(job)) {
            Some(p) => o
                .write_all(&[1])
                .and_then(|()| o.write_all(&three(p.width, p.height, p.pages)))
                .and_then(|()| o.write_all(&three(p.full.0, p.full.1, 0)))
                .and_then(|()| o.write_all(&p.data)),
            None => o.write_all(&[0]),
        };
        if r.and_then(|()| o.flush()).is_err() {
            return;
        }
    }
}

struct Worker {
    /// Endet mit diesem Wert (`kill_on_drop`).
    _child: Child,
    i: ChildStdin,
    o: ChildStdout,
}

/// Gibt Bilder nacheinander an den eigenen Prozess. Er startet beim ersten Bild
/// und endet mit diesem Wert.
pub struct Converter {
    program: PathBuf,
    worker: Mutex<Option<Worker>>,
}

impl Converter {
    /// `program`: Datei, die mit [`ARG`] [`worker`] ausführt.
    pub fn new(program: PathBuf) -> Converter {
        Converter {
            program,
            worker: Mutex::new(None),
        }
    }

    /// Wie [`decode`], im eigenen Prozess.
    pub async fn convert(&self, file: &[u8], job: Job) -> Option<Pixels> {
        if file.is_empty() || file.len() > job.max_file() {
            return None;
        }
        let mut slot = self.worker.lock().await;
        // Herausgenommen: Bricht der Aufrufer ab, endet der Prozess, statt eine
        // Antwort dem nächsten Bild zuzuordnen.
        let mut w = match slot.take() {
            Some(w) => w,
            None => start(self.program.as_os_str())?,
        };
        let r = tokio::time::timeout(job.timeout(), exchange(&mut w, file, job)).await;
        let r = r.ok()?.ok()?;
        *slot = Some(w);
        r
    }
}

fn start(program: &OsStr) -> Option<Worker> {
    let mut c = Command::new(program);
    c.arg(ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // Kein Konsolenfenster (CREATE_NO_WINDOW).
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let mut child = c.spawn().ok()?;
    let (i, o) = (child.stdin.take()?, child.stdout.take()?);
    Some(Worker {
        _child: child,
        i,
        o,
    })
}

async fn exchange(w: &mut Worker, file: &[u8], job: Job) -> std::io::Result<Option<Pixels>> {
    let len = u32::try_from(file.len()).unwrap_or(u32::MAX);
    w.i.write_all(&job.to_bytes()).await?;
    w.i.write_all(&len.to_le_bytes()).await?;
    w.i.write_all(file).await?;
    w.i.flush().await?;
    match w.o.read_u8().await? {
        0 => Ok(None),
        1 => {
            let mut head = [0; 12];
            w.o.read_exact(&mut head).await?;
            let (width, height, pages) = numbers(head);
            w.o.read_exact(&mut head).await?;
            let (fw, fh, _) = numbers(head);
            let mut p = Pixels {
                width,
                height,
                pages,
                full: (fw, fh),
                data: Vec::new(),
            };
            // Erst prüfen, dann Speicher belegen.
            if !p.valid() {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            p.data = vec![0; p.len()];
            w.o.read_exact(&mut p.data).await?;
            Ok(Some(p))
        }
        _ => Err(std::io::ErrorKind::InvalidData.into()),
    }
}
