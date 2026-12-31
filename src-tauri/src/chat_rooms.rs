//! Räume, Verlauf und Profilbilder für die Oberfläche (#215). Alles gilt nur,
//! solange der Tresor offen und der Chat verbunden ist; eine Sperre verwirft
//! den Stand.

use std::sync::{Arc, Mutex, MutexGuard};

use chatkern::alerts::Alert;
use chatkern::rooms::{self, Room};
use chatkern::spaces::{self, Space};
use chatkern::timeline::{Change, Members, Person, Timeline};
use chatkern::trust::{self, Known};
use chatkern::{Chat, avatar};
use mailkern::chat::ChatContact;
use mailkern::store::Db;
use serde::Serialize;
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;

use crate::chat::msg;
use crate::{AppState, CmdResult};

/// Neue Raumliste (`Vec<Room>`).
const EVENT_ROOMS: &str = "chat-rooms";
/// Spaces, in denen ich Mitglied bin (`Vec<Space>`).
const EVENT_SPACES: &str = "chat-spaces";
/// Personen mit neuer Identität im geöffneten Raum ([`Changed`]).
const EVENT_CHANGED: &str = "chat-changed";
/// Wer im geöffneten Raum gerade schreibt ([`Writers`]).
const EVENT_TYPING: &str = "chat-typing";
/// So viele Profilbilder lädt die App gleichzeitig.
const LOADS: usize = 4;

pub(crate) struct RoomState {
    inner: Mutex<Inner>,
    loads: Semaphore,
}

#[derive(Default)]
struct Inner {
    list: Vec<Room>,
    spaces: Vec<Space>,
    open: Option<Open>,
    /// Zählt das Öffnen: Bei schnellem Wechsel gilt nur der letzte Raum.
    opening: u64,
    /// Der zuletzt gewünschte Raum, auch wenn er sich noch öffnet.
    wanted: Option<String>,
    /// Eigener Prozess für fremde Bilder.
    images: Option<Arc<bild::Converter>>,
}

#[derive(Clone, Serialize)]
struct Changed<'a> {
    room: &'a str,
    people: Vec<(Person, Known)>,
}

#[derive(Clone, Serialize)]
struct Writers<'a> {
    room: &'a str,
    people: Vec<Person>,
}

/// Der geöffnete Raum.
struct Open {
    room: String,
    timeline: Arc<Timeline>,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl Open {
    /// Hält fest, bis wohin gelesen ist.
    fn leave(self) {
        let t = Arc::clone(&self.timeline);
        tauri::async_runtime::spawn(async move { t.leave().await });
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Default for RoomState {
    fn default() -> Self {
        RoomState {
            inner: Mutex::default(),
            loads: Semaphore::new(LOADS),
        }
    }
}

impl RoomState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Verwirft Liste, Raum und Bildprozess.
    pub(crate) fn clear(&self) {
        let mut i = self.lock();
        *i = Inner {
            opening: i.opening + 1,
            ..Inner::default()
        };
    }

    fn images(&self) -> Option<Arc<bild::Converter>> {
        let mut i = self.lock();
        if i.images.is_none() {
            let exe = std::env::current_exe().ok()?;
            i.images = Some(Arc::new(bild::Converter::new(exe)));
        }
        i.images.clone()
    }
}

/// Hält Räume und Spaces aktuell, bis der Tresor sperrt.
pub(crate) async fn watch(app: &AppHandle, chat: &Chat) {
    let state = app.state::<Arc<AppState>>();
    tokio::join!(
        rooms::watch(chat, |list| {
            state.chat.rooms.lock().list = list.to_vec();
            let _ = app.emit(EVENT_ROOMS, list);
        }),
        spaces::watch(chat, |list| {
            state.chat.rooms.lock().spaces = list.to_vec();
            let _ = app.emit(EVENT_SPACES, list);
        })
    );
}

/// Leere Liste: Die Oberfläche schließt den geöffneten Raum.
pub(crate) fn gone(app: &AppHandle) {
    let _ = app.emit(EVENT_ROOMS, Vec::<Room>::new());
    let _ = app.emit(EVENT_SPACES, Vec::<Space>::new());
}

/// Zeigt eine Systemmeldung, außer der Raum liegt gerade offen vorn. Ein
/// verborgenes Fenster kann unter Linux noch als aktiv gelten. `session`:
/// Nach einer Sperre erscheint nichts mehr aus der alten Sitzung.
pub(crate) fn announce(app: &AppHandle, session: u64, a: Alert) {
    let state = app.state::<Arc<AppState>>();
    let front = app.get_webview_window("main").is_some_and(|w| {
        w.is_focused().unwrap_or(false)
            && w.is_visible().unwrap_or(true)
            && !w.is_minimized().unwrap_or(false)
    });
    if front && state.chat.rooms.lock().wanted.as_ref() == Some(&a.room) {
        return;
    }
    crate::notify::new_chat(app, session, &a);
}

pub(crate) fn chat(state: &AppState) -> CmdResult<Arc<Chat>> {
    state
        .chat
        .open()
        .ok_or_else(|| "Der Chat ist nicht verbunden.".to_owned())
}

/// Verbindung und Verlauf, wenn `room` noch geöffnet ist.
pub(crate) fn opened(state: &AppState, room: &str) -> CmdResult<(Arc<Chat>, Arc<Timeline>)> {
    let c = chat(state)?;
    let i = state.chat.rooms.lock();
    match &i.open {
        Some(o) if o.room == room => Ok((c, Arc::clone(&o.timeline))),
        _ => Err("Der Raum ist nicht mehr geöffnet.".into()),
    }
}

/// Leer, solange nichts verbunden oder der Tresor gesperrt ist.
#[tauri::command]
pub fn chat_rooms(state: State<'_, Arc<AppState>>) -> Vec<Room> {
    match state.chat.open() {
        Some(c) if c.client().is_ok() => state.chat.rooms.lock().list.clone(),
        _ => Vec::new(),
    }
}

#[tauri::command]
pub fn chat_spaces(state: State<'_, Arc<AppState>>) -> Vec<Space> {
    match state.chat.open() {
        Some(c) if c.client().is_ok() => state.chat.rooms.lock().spaces.clone(),
        _ => Vec::new(),
    }
}

/// Öffnet einen Raum statt des bisherigen. `changes` erhält erst den ganzen
/// Verlauf, dann jede Änderung. `at`: Fundstelle, bei der er beginnt.
/// `thread`: nur der Thread, der mit dieser Nachricht beginnt.
#[tauri::command]
pub async fn chat_room_open(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    room: String,
    at: Option<String>,
    thread: Option<String>,
    changes: Channel<Vec<Change>>,
) -> CmdResult<()> {
    let c = chat(&state)?;
    let opening = {
        let mut i = state.chat.rooms.lock();
        if let Some(o) = i.open.take() {
            o.leave();
        }
        i.wanted = Some(room.clone());
        i.opening += 1;
        i.opening
    };
    let timeline = match thread {
        Some(root) => Timeline::thread(&c, &room, &root).await,
        None => Timeline::open(&c, &room, at.as_deref()).await,
    };
    let timeline = Arc::new(timeline.map_err(|e| {
        // Nichts ist offen: Mitteilungen aus diesem Raum erscheinen weiter.
        let mut i = state.chat.rooms.lock();
        if i.opening == opening {
            i.wanted = None;
            c.idle();
        }
        msg(e)
    })?);
    let (t, c2, r) = (Arc::clone(&timeline), Arc::clone(&c), room.clone());
    let task = tauri::async_runtime::spawn(async move {
        let send = |l: Vec<Change>| {
            let _ = changes.send(l);
        };
        let changed = |people| {
            let _ = app.emit(EVENT_CHANGED, Changed { room: &r, people });
        };
        let writers = |people| {
            let _ = app.emit(EVENT_TYPING, Writers { room: &r, people });
        };
        tokio::join!(
            t.follow(&c2, send),
            t.members(),
            t.writers(&c2, writers),
            trust::changed(&c2, &r, changed)
        );
    });
    let open = Open {
        room,
        timeline,
        task,
    };
    let mut i = state.chat.rooms.lock();
    if i.opening != opening {
        return Err("Inzwischen ist ein anderer Raum geöffnet.".into());
    }
    // Inzwischen gesperrt oder neu verbunden: `open` endet hier.
    if state.chat.open().is_some_and(|now| Arc::ptr_eq(&now, &c)) {
        open.timeline.shown(&c);
        i.open = Some(open);
        Ok(())
    } else {
        Err("Der Chat ist nicht mehr verbunden.".into())
    }
}

#[tauri::command]
pub fn chat_room_close(state: State<'_, Arc<AppState>>, room: String) {
    let mut i = state.chat.rooms.lock();
    if i.wanted.as_ref() == Some(&room) {
        if let Some(o) = i.open.take() {
            o.leave();
        }
        i.wanted = None;
        i.opening += 1;
        drop(i);
        if let Ok(c) = chat(&state) {
            c.idle();
        }
    }
}

/// Lädt ältere Nachrichten. `true`: Es gibt keine älteren.
#[tauri::command]
pub async fn chat_room_older(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<bool> {
    let (c, t) = opened(&state, &room)?;
    t.older(&c).await.map_err(msg)
}

/// Lädt neuere Nachrichten nach einer Fundstelle. `true`: Das Ende ist
/// erreicht.
#[tauri::command]
pub async fn chat_room_newer(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<bool> {
    let (c, t) = opened(&state, &room)?;
    t.newer(&c).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_room_read(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.read(&c).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_send(
    state: State<'_, Arc<AppState>>,
    room: String,
    text: String,
    reply: Option<String>,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    match reply {
        Some(to) => t.reply(&c, &to, &text).await,
        None => t.send(&c, &text).await,
    }
    .map_err(msg)
}

#[tauri::command]
pub async fn chat_edit(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
    text: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.edit(&c, &key, &text).await.map_err(msg)
}

/// Löscht eine eigene Nachricht für alle.
#[tauri::command]
pub async fn chat_delete(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.delete(&c, &key).await.map_err(msg)
}

/// Setzt die eigene Reaktion oder nimmt sie zurück.
#[tauri::command]
pub async fn chat_react(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
    reaction: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.react(&c, &key, &reaction).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_typing(state: State<'_, Arc<AppState>>, room: String, on: bool) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.typing(&c, on).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_send_retry(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.retry(&c, &key).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_send_discard(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.discard(&c, &key).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_invite_accept(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<()> {
    let c = chat(&state)?;
    rooms::join(&c, &room).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_invite_decline(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<()> {
    let c = chat(&state)?;
    rooms::decline(&c, &room).await.map_err(msg)
}

/// Wen eine Nachricht im geöffneten Raum erwähnen kann.
#[tauri::command]
pub async fn chat_members(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<Members> {
    let (c, t) = opened(&state, &room)?;
    t.people(&c).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_draft(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<String> {
    let (c, t) = opened(&state, &room)?;
    t.draft(&c).await.map_err(msg)
}

/// Speichert den Entwurf eines Raums, auch wenn er nicht mehr geöffnet ist.
#[tauri::command]
pub async fn chat_draft_set(
    state: State<'_, Arc<AppState>>,
    room: String,
    text: String,
) -> CmdResult<()> {
    let c = chat(&state)?;
    rooms::set_draft(&c, &room, &text).await.map_err(msg)
}

/// Meldet eine Nachricht dem Betreiber des eigenen Servers.
#[tauri::command]
pub async fn chat_report(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
    reason: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    t.report(&c, &key, &reason).await.map_err(msg)
}

/// Matrix-Adressen der blockierten Personen.
#[tauri::command]
pub async fn chat_blocked(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<String>> {
    let c = chat(&state)?;
    rooms::blocked(&c).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_block(
    state: State<'_, Arc<AppState>>,
    person: String,
    on: bool,
) -> CmdResult<()> {
    let c = chat(&state)?;
    rooms::block(&c, &person, on).await.map_err(msg)
}

/// Leitet eine Textnachricht aus dem geöffneten Raum weiter: in einen Raum
/// (`!…`) oder an eine Person (`@…`).
#[tauri::command]
pub async fn chat_forward(
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
    to: String,
) -> CmdResult<()> {
    let (c, t) = opened(&state, &room)?;
    let target = if to.starts_with('@') {
        rooms::direct(&c, &to).await
    } else {
        rooms::joined(&c, &to)
    };
    t.forward(&c, &key, &target.map_err(msg)?)
        .await
        .map_err(msg)
}

/// Öffnet den Link `link` einer Nachricht im Browser. Die Adresse kommt aus
/// dem Kern; die Oberfläche fragt vorher nach.
#[tauri::command]
pub async fn chat_open_link(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    room: String,
    key: String,
    link: usize,
) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let (c, t) = opened(&state, &room)?;
    let href = t.link(&c, &key, link).await.map_err(msg)?;
    app.opener()
        .open_url(href.as_str(), None::<&str>)
        .map_err(|_| "Der Browser konnte nicht geöffnet werden.".to_owned())
}

/// Kontakte mit Matrix-Adresse aus dem Adressbuch.
#[tauri::command]
pub async fn chat_contacts(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<ChatContact>> {
    let d = crate::phone::unlocked_db(&state)?;
    crate::blocking(move || {
        d.run(|c| mailkern::chat::contacts(c))
            .map_err(|e| e.to_string())
    })
    .await
}

/// Profilbild als Bildpunkte (RGBA, [`bild::SIDE`] im Quadrat).
#[tauri::command]
pub async fn chat_avatar(state: State<'_, Arc<AppState>>, uri: String) -> CmdResult<Response> {
    let none = || msg(chatkern::Error::Picture);
    let c = chat(&state)?;
    let _one = state.chat.rooms.loads.acquire().await.map_err(|_| none())?;
    let file = avatar::load(&c, &uri).await.map_err(msg)?;
    let images = state.chat.rooms.images().ok_or_else(none)?;
    let px = images
        .convert(&file, bild::Job::Avatar)
        .await
        .ok_or_else(none)?
        .data;
    c.client().map_err(msg)?;
    Ok(Response::new(px))
}
