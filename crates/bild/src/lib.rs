//! Fremde Bilder sicher anzeigen (#215).
//!
//! Ein eigener Prozess liest das Bild und gibt nur Bildpunkte in fester Größe
//! zurück. Stürzt er ab, hängt er oder antwortet er falsch, beendet ihn die App
//! und zeigt kein Bild. Die Oberfläche erhält nie die Originaldatei.
//!
//! Der Prozess ist die App selbst mit [`ARG`]. Er bekommt nur das Bild, keine
//! Schlüssel und keine Pfade. Er läuft mit den Rechten des Nutzers; eine
//! Abschottung durch das Betriebssystem ist er nicht.

#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, Limits};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

/// Mit diesem Argument gestartet, wandelt die App nur Bilder um ([`worker`]).
pub const ARG: &str = "--bild-lesen";
/// Kantenlänge eines Profilbilds in Bildpunkten.
pub const SIDE: u32 = 96;
/// Länge des Ergebnisses: RGBA, Zeile für Zeile.
pub const LEN: usize = (SIDE * SIDE * 4) as usize;
/// Größte angenommene Datei.
pub const MAX_FILE: usize = 5 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;
const MAX_ALLOC: u64 = 96 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Wandelt eine Datei in ein quadratisches Bild um. Das Format bestimmt der
/// Inhalt. `None`: kein erlaubtes, ein beschädigtes oder ein zu großes Bild.
pub fn decode(file: &[u8]) -> Option<Vec<u8>> {
    let format = image::guess_format(file).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    let mut r = ImageReader::with_format(Cursor::new(file), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_ALLOC);
    r.limits(limits);
    let img = r.decode().ok()?;
    let out = img.resize_to_fill(SIDE, SIDE, FilterType::Triangle);
    let out = out.into_rgba8().into_raw();
    (out.len() == LEN).then_some(out)
}

/// Hauptprogramm des eigenen Prozesses: liest Bilder von der Standardeingabe
/// (Länge als vier Bytes, dann die Datei), antwortet mit `1` und den
/// Bildpunkten oder mit `0`. Endet mit der Eingabe.
pub fn worker() {
    let (mut i, mut o) = (std::io::stdin().lock(), std::io::stdout().lock());
    loop {
        let mut len = [0u8; 4];
        if i.read_exact(&mut len).is_err() {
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
        let r = match decode(&file) {
            Some(px) => o.write_all(&[1]).and_then(|()| o.write_all(&px)),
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
    pub async fn convert(&self, file: &[u8]) -> Option<Vec<u8>> {
        if file.is_empty() || file.len() > MAX_FILE {
            return None;
        }
        let mut slot = self.worker.lock().await;
        // Herausgenommen: Bricht der Aufrufer ab, endet der Prozess, statt eine
        // Antwort dem nächsten Bild zuzuordnen.
        let mut w = match slot.take() {
            Some(w) => w,
            None => start(self.program.as_os_str())?,
        };
        let r = tokio::time::timeout(TIMEOUT, exchange(&mut w, file)).await;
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

async fn exchange(w: &mut Worker, file: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
    let len = u32::try_from(file.len()).unwrap_or(u32::MAX);
    w.i.write_all(&len.to_le_bytes()).await?;
    w.i.write_all(file).await?;
    w.i.flush().await?;
    match w.o.read_u8().await? {
        0 => Ok(None),
        1 => {
            let mut px = vec![0; LEN];
            w.o.read_exact(&mut px).await?;
            Ok(Some(px))
        }
        _ => Err(std::io::ErrorKind::InvalidData.into()),
    }
}
