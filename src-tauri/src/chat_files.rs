//! Dateien im Chat (#215, Schritt 5): anzeigen, speichern, auswählen, senden.
//! Die Oberfläche erhält Bildpunkte und Namen, nie Pfade oder fremde Dateien.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use bild::{Job, Pixels};
use chatkern::files::{self, Kind, Outgoing, Picture};
use mailkern::drafts::mime_for;
use serde::Serialize;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::attachments::ExportResult;
use crate::chat::msg;
use crate::chat_rooms::{chat, opened};
use crate::{AppState, CmdResult};

/// Abgelegte Dateien sind angenommen ([`Dropped`]).
const EVENT: &str = "chat-files";
/// So viele Dateien nimmt eine Nachricht an.
const MAX_PICKS: usize = 10;
/// Nur eine große Datei gleichzeitig im Arbeitsspeicher umwandeln.
const LOADS: usize = 2;
/// Größe der Vorschau, die beim Senden mitgeht.
const PREVIEW: Job = Job::Fit {
    width: 800,
    height: 600,
    page: 0,
};
const NO_PREVIEW: &str = "Diese Datei lässt sich nicht anzeigen. Du kannst sie speichern.";

pub(crate) struct FileState {
    inner: Mutex<Inner>,
    loads: Semaphore,
}

#[derive(Default)]
struct Inner {
    /// Raum, der abgelegte Dateien annimmt.
    drop: Option<String>,
    picks: Vec<Pick>,
    next: u64,
    /// Eigener Prozess; getrennt von den Profilbildern, damit eine langsame
    /// Datei sie nicht aufhält.
    converter: Option<Arc<bild::Converter>>,
}

/// Ausgewählt, aber noch nicht gesendet. Liegt nur im Arbeitsspeicher.
struct Pick {
    id: u64,
    room: String,
    name: String,
    data: Zeroizing<Vec<u8>>,
    view: Option<Arc<Pixels>>,
}

impl Default for FileState {
    fn default() -> Self {
        FileState {
            inner: Mutex::default(),
            loads: Semaphore::new(LOADS),
        }
    }
}

impl FileState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn clear(&self) {
        let mut i = self.lock();
        *i = Inner {
            next: i.next,
            ..Inner::default()
        };
    }

    fn converter(&self) -> Option<Arc<bild::Converter>> {
        let mut i = self.lock();
        if i.converter.is_none() {
            let exe = std::env::current_exe().ok()?;
            i.converter = Some(Arc::new(bild::Converter::new(exe)));
        }
        i.converter.clone()
    }

    async fn convert(&self, file: &[u8], job: Job) -> Option<Pixels> {
        self.converter()?.convert(file, job).await
    }
}

/// Maße, Seitenzahl und ob es ein PDF ist (je vier Bytes), dann die Bildpunkte.
fn answer(p: &Pixels, pdf: bool) -> Response {
    let mut out = Vec::with_capacity(16 + p.data.len());
    for n in [p.width, p.height, p.pages, pdf.into()] {
        out.extend(n.to_le_bytes());
    }
    out.extend(&p.data);
    Response::new(out)
}

/// Bild oder PDF-Seite einer Nachricht. `auto`: für den Verlauf, ohne Klick;
/// dafür gelten engere Grenzen.
#[tauri::command]
pub async fn chat_file_view(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
    page: u32,
    width: u32,
    height: u32,
    auto: bool,
) -> CmdResult<Response> {
    let (c, t) = opened(&state, &room)?;
    let s = &state.chat.files;
    let _one = s
        .loads
        .acquire()
        .await
        .map_err(|_| msg(chatkern::Error::File))?;
    let file = if auto {
        t.preview(&c, &key).await
    } else {
        t.view(&c, &key).await
    };
    let file = file.map_err(msg)?;
    let job = Job::Fit {
        width,
        height,
        page,
    };
    // Was es ist, sagt der Inhalt. Anderes erreicht den Konverter nicht.
    let kind = files::detect(&file).map(|(k, _)| k);
    let p = match kind {
        Some(_) => s.convert(&file, job).await,
        None => None,
    };
    c.client().map_err(msg)?;
    let p = p.ok_or_else(|| NO_PREVIEW.to_owned())?;
    Ok(answer(&p, kind == Some(Kind::Pdf)))
}

/// Art einer Datei nach ihrem Inhalt; lädt dafür nur die ersten Bytes.
#[tauri::command]
pub async fn chat_file_kind(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
) -> CmdResult<Kind> {
    let (c, t) = opened(&state, &room)?;
    let _one = state
        .chat
        .files
        .loads
        .acquire()
        .await
        .map_err(|_| msg(chatkern::Error::File))?;
    t.kind(&c, &key).await.map_err(msg)
}

/// Speichert die Datei einer Nachricht; der Kern öffnet den Dialog.
#[tauri::command]
pub async fn chat_file_save(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
) -> CmdResult<ExportResult> {
    let vault = state
        .vault()
        .ok_or_else(|| tresor::Error::Locked.to_string())?;
    let session = vault.current_session();
    let (c, t) = opened(&state, &room)?;
    let (f, data) = t.file(&c, &key).await.map_err(msg)?;
    let name = mailkern::mime::clean_filename(&f.name);
    crate::attachments::save(&app, &vault, session, name, data).await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickView {
    id: u64,
    name: String,
    size: usize,
    /// Es gibt eine Vorschau ([`chat_pick_view`]).
    picture: bool,
}

#[derive(Clone, Serialize)]
struct Dropped {
    room: String,
    picks: Vec<PickView>,
    error: Option<String>,
}

fn read(path: &Path) -> CmdResult<(String, Zeroizing<Vec<u8>>)> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let fail = |e: &str| format!("{}: {e}", if name.is_empty() { "Datei" } else { &name });
    let meta = std::fs::metadata(path).map_err(|_| fail("Datei kann nicht gelesen werden."))?;
    if !meta.is_file() {
        return Err(fail("Nur Dateien lassen sich senden."));
    }
    if meta.len() == 0 {
        return Err(fail("Die Datei ist leer."));
    }
    if meta.len() > files::MAX_SEND {
        return Err(fail("Die Datei ist zu groß (höchstens 100 MB)."));
    }
    let data = std::fs::read(path).map_err(|_| fail("Datei kann nicht gelesen werden."))?;
    Ok((name, Zeroizing::new(data)))
}

/// Nimmt Dateien für eine Nachricht in `room` an.
async fn add(
    state: &AppState,
    room: &str,
    list: Vec<(String, Zeroizing<Vec<u8>>)>,
) -> CmdResult<Vec<PickView>> {
    let c = chat(state)?;
    let s = &state.chat.files;
    let mut out = Vec::new();
    for (name, data) in list {
        let image = matches!(files::detect(&data), Some((Kind::Image, _)));
        let view = if image {
            s.convert(&data, PREVIEW).await.map(Arc::new)
        } else {
            None
        };
        // Inzwischen gesperrt: nichts aufheben.
        c.client().map_err(msg)?;
        let mut i = s.lock();
        // Raum inzwischen verlassen: Die Auswahl gilt nicht mehr.
        if i.drop.as_deref() != Some(room) {
            return Ok(Vec::new());
        }
        if i.picks.iter().filter(|p| p.room == room).count() >= MAX_PICKS {
            return Err(format!("Höchstens {MAX_PICKS} Dateien auf einmal."));
        }
        i.next += 1;
        let p = Pick {
            id: i.next,
            room: room.to_owned(),
            name,
            data,
            view,
        };
        out.push(PickView {
            id: p.id,
            name: p.name.clone(),
            size: p.data.len(),
            picture: p.view.is_some(),
        });
        i.picks.push(p);
    }
    Ok(out)
}

async fn read_all(paths: Vec<PathBuf>) -> CmdResult<Vec<(String, Zeroizing<Vec<u8>>)>> {
    if paths.len() > MAX_PICKS {
        return Err(format!("Höchstens {MAX_PICKS} Dateien auf einmal."));
    }
    crate::blocking(move || paths.iter().map(|p| read(p)).collect()).await
}

/// Öffnet den Systemdialog. Die Oberfläche erhält Namen und Größen.
#[tauri::command]
pub async fn chat_pick(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    room: String,
) -> CmdResult<Vec<PickView>> {
    use tauri_plugin_dialog::DialogExt;
    let before = chat(&state)?;
    let chosen = crate::blocking(move || {
        let d = app.dialog().file().set_title("Dateien senden");
        Ok(d.blocking_pick_files().unwrap_or_default())
    })
    .await?;
    let paths = chosen.into_iter().map(|f| f.into_path());
    let paths = paths
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Dieser Speicherort wird nicht unterstützt.".to_owned())?;
    let list = read_all(paths).await?;
    before.client().map_err(msg)?;
    add(&state, &room, list).await
}

/// Nimmt ein eingefügtes Bild an: Bytes im Rumpf, Raum im Kopf `room`.
#[tauri::command]
pub async fn chat_paste(
    state: State<'_, Arc<AppState>>,
    request: Request<'_>,
) -> CmdResult<Vec<PickView>> {
    let bad = || "Das Bild lässt sich nicht einfügen.".to_owned();
    let InvokeBody::Raw(data) = request.body() else {
        return Err(bad());
    };
    let room = request.headers().get("room");
    let room = room.and_then(|r| r.to_str().ok()).ok_or_else(bad)?;
    if data.is_empty() || data.len() > bild::MAX_FILE {
        return Err(bad());
    }
    let ext = match files::detect(data) {
        Some((Kind::Image, "image/jpeg")) => "jpg",
        Some((Kind::Image, t)) => t.trim_start_matches("image/"),
        _ => return Err(bad()),
    };
    let file = (format!("Bild.{ext}"), Zeroizing::new(data.clone()));
    add(&state, room, vec![file]).await
}

/// Vorschau einer ausgewählten Datei.
#[tauri::command]
pub fn chat_pick_view(state: State<'_, Arc<AppState>>, id: u64) -> CmdResult<Response> {
    chat(&state)?;
    let i = state.chat.files.lock();
    let p = i.picks.iter().find(|p| p.id == id);
    let v = p.and_then(|p| p.view.as_deref());
    v.map(|v| answer(v, false))
        .ok_or_else(|| NO_PREVIEW.to_owned())
}

#[tauri::command]
pub fn chat_pick_remove(state: State<'_, Arc<AppState>>, id: u64) {
    state.chat.files.lock().picks.retain(|p| p.id != id);
}

/// Raum, der abgelegte Dateien annimmt; `None`, wenn keiner offen ist.
#[tauri::command]
pub fn chat_drop(state: State<'_, Arc<AppState>>, room: Option<String>) {
    let mut i = state.chat.files.lock();
    if i.drop != room {
        i.picks.clear();
    }
    i.drop = room;
}

/// Sendet die ausgewählten Dateien; `text` steht bei der ersten.
#[tauri::command]
pub async fn chat_send_files(
    state: State<'_, Arc<AppState>>,
    room: String,
    ids: Vec<u64>,
    text: String,
    reply: Option<String>,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    let mut out = Vec::new();
    {
        let i = state.chat.files.lock();
        for p in i.picks.iter().filter(|p| ids.contains(&p.id)) {
            // Ein Raum bekommt nie Dateien, die für einen anderen gedacht sind.
            if p.room != room {
                return Err(msg(chatkern::Error::NoRoom));
            }
            out.push(Outgoing {
                mime: mime_for(&p.name).to_owned(),
                name: p.name.clone(),
                data: p.data.clone(),
                picture: p.view.as_ref().map(|v| Picture {
                    width: v.full.0,
                    height: v.full.1,
                    preview: bild::jpeg(v).map(|j| (j, v.width, v.height)),
                }),
            });
        }
    }
    t.send_files(&c, out, &text, reply.as_deref())
        .await
        .map_err(msg)?;
    let mut i = state.chat.files.lock();
    i.picks.retain(|p| !ids.contains(&p.id));
    Ok(())
}

/// Vom System abgelegte Dateien. `false`: Es ist kein Raum offen.
pub(crate) fn dropped(app: &AppHandle, state: &Arc<AppState>, paths: &[PathBuf]) -> bool {
    let Some(room) = state.chat.files.lock().drop.clone() else {
        return false;
    };
    let (app, paths) = (app.clone(), paths.to_vec());
    tauri::async_runtime::spawn(async move {
        let state = app.state::<Arc<AppState>>();
        let r = async { add(&state, &room, read_all(paths).await?).await };
        let (picks, error) = match r.await {
            Ok(p) => (p, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let _ = app.emit(EVENT, Dropped { room, picks, error });
    });
    true
}
