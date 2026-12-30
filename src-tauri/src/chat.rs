//! Matrix-Chat: Konto, Verbindung und Status; der Kern steht in
//! `crates/chatkern`. Räume und Nachrichten stehen in `chat_rooms`.
//!
//! - Ausgeschaltet (Standard) gibt es keinen Reiter und keine Verbindung.
//! - Der Chat verbindet sich direkt mit dem Homeserver, auf Wunsch nur über
//!   den Relay (Entscheidung des Inhabers).
//! - Konto und Nachrichten liegen im Tresor, die Token der Sitzung im
//!   Schlüsselbund, das Passwort nirgends.
//! - Gesperrt (Entscheidung des Inhabers): Die Verbindung besteht weiter,
//!   prüft aber nur die Sitzung und, wenn gewünscht, ob es etwas Neues gibt
//!   („Neue Chat-Nachricht“). Schlüssel ruft sie nicht ab.
//!   Dafür liegen in `chat.json` im Konfigurationsordner (nur vom Kern
//!   geschrieben) Homeserver, Matrix-Adresse und Gerätekennung, keine Token.
//!   Ein geänderter Homeserver bekommt kein Token: Der Eintrag im
//!   Schlüsselbund ist an ihn gebunden.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chatkern::connection::{self, End, Reason, Status, TokenStore};
use chatkern::login::{self, Known, Method};
use chatkern::{Chat, Net, Session, Tokens};
use mailkern::autoconfig;
use mailkern::chat::{self as konto, ChatAccount};
use mailkern::credentials::{CachedStore, CredentialKey, CredentialStore};
use mailkern::relay::{self, RelayConfig, Url};
use mailkern::store::{Db, VaultDb};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{Notify, watch};
use tresor::Vault;
use zeroize::Zeroizing;

use crate::{AppState, CmdResult};

/// Neuer Stand der Verbindung ([`ChatView`]).
const EVENT_STATE: &str = "chat-status";
const FILE: &str = "chat.json";
const SHUTDOWN: Duration = Duration::from_secs(5);

// ------------------------------------------------------------- chat.json

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Local {
    enabled: bool,
    /// Auch gesperrt verbunden.
    locked: bool,
    /// Über den Relay statt direkt zum Homeserver.
    relay: bool,
    /// Nur gesetzt, wenn `enabled` und `locked` gelten.
    account: Option<ChatAccount>,
}

impl Default for Local {
    fn default() -> Self {
        Local {
            enabled: false,
            locked: true,
            relay: false,
            account: None,
        }
    }
}

impl Local {
    fn load(dir: &Path) -> Local {
        let mut l: Local = crate::notify::read_json(&dir.join(FILE));
        // Datei außerhalb des Tresors: wie Nutzereingaben prüfen.
        l.account = l.account.and_then(|a| a.validate().ok());
        l
    }
}

// -------------------------------------------------------------- Zustand

#[derive(Default)]
pub(crate) struct ChatState {
    inner: Mutex<Inner>,
    /// Verbinden, Trennen, An- und Abmelden nacheinander.
    switching: tokio::sync::Mutex<()>,
    /// Bricht eine laufende Anmeldung ab.
    cancel: Notify,
    /// Raumliste, geöffneter Raum und Bilder; leer, wenn nichts verbunden ist.
    pub(crate) rooms: crate::chat_rooms::RoomState,
    pub(crate) search: crate::chat_search::SearchState,
    pub(crate) trust: crate::chat_trust::TrustState,
    pub(crate) files: crate::chat_files::FileState,
}

#[derive(Default)]
struct Inner {
    local: Local,
    /// Es ist ein Konto angemeldet, auch wenn nichts verbunden ist.
    known: bool,
    status: Status,
    /// Zählt Verbindungen; Meldungen einer beendeten gelten nicht mehr.
    generation: u64,
    running: Option<Running>,
}

struct Running {
    mode: Mode,
    route: Route,
    account: ChatAccount,
    stop: watch::Sender<bool>,
    retry: Arc<Notify>,
    task: tauri::async_runtime::JoinHandle<()>,
    /// Die offene Verbindung, für das Abmelden.
    chat: Arc<Mutex<Option<Arc<Chat>>>>,
}

/// Weg zum Homeserver.
#[derive(Clone)]
enum Route {
    Direct,
    Relay(Arc<RelayConfig>),
    /// Der Relay ist gewünscht, aber aus oder nicht eingerichtet. Dann gibt es
    /// keine Verbindung, auch keine direkte.
    Blocked,
}

impl Route {
    fn new(over_relay: bool, relay: relay::Mode) -> Route {
        match (over_relay, relay) {
            (false, _) => Route::Direct,
            (true, relay::Mode::Relay(c)) => Route::Relay(c),
            (true, relay::Mode::Direct | relay::Mode::Blocked(_)) => Route::Blocked,
        }
    }

    fn same(&self, other: &Route) -> bool {
        match (self, other) {
            (Route::Direct, Route::Direct) | (Route::Blocked, Route::Blocked) => true,
            (Route::Relay(a), Route::Relay(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

fn route(state: &AppState) -> Route {
    Route::new(state.chat.lock().local.relay, relay::mode())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Entsperrt, in dieser Tresorsitzung.
    Open(u64),
    Locked,
}

impl ChatState {
    /// Offene Verbindung; `None`, solange gesperrt oder nicht angemeldet.
    pub(crate) fn open(&self) -> Option<Arc<Chat>> {
        let i = self.lock();
        let slot = &i.running.as_ref()?.chat;
        slot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Stand für die Oberfläche, auch gesperrt: keine Adressen, keine Namen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatView {
    enabled: bool,
    /// Eingeschaltet, und ein Konto ist angemeldet.
    account: bool,
    connection: Status,
}

fn view(i: &Inner) -> ChatView {
    ChatView {
        enabled: i.local.enabled,
        account: i.local.enabled && i.known,
        connection: i.status,
    }
}

fn emit(app: &AppHandle) {
    let v = view(&app.state::<Arc<AppState>>().chat.lock());
    let _ = app.emit(EVENT_STATE, v);
}

pub(crate) fn db(state: &AppState) -> CmdResult<VaultDb> {
    state
        .vault()
        .and_then(VaultDb::new)
        .ok_or_else(|| tresor::Error::Locked.to_string())
}

pub(crate) fn kern(e: mailkern::Error) -> String {
    e.to_string()
}

pub(crate) fn msg(e: chatkern::Error) -> String {
    e.to_string()
}

fn config_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    crate::appdirs::config(app).map_err(|_| "Interner Fehler.".to_owned())
}

/// Zertifikatsprüfung der App und der eingestellte Weg.
fn net(state: &AppState, route: Route) -> CmdResult<Net> {
    let tls = mailkern::tls::client_config(&state.trust).map_err(kern)?;
    let proxy = match route {
        Route::Direct => None,
        Route::Relay(c) => Some(relay::http_proxy(c).map_err(kern)?),
        Route::Blocked => {
            return Err(
                "Der Chat soll über den Relay laufen, der Relay ist aber nicht eingeschaltet."
                    .into(),
            );
        }
    };
    Ok(Net {
        tls: (*tls).clone(),
        proxy,
    })
}

fn session_of(a: &ChatAccount, tokens: Tokens) -> Option<Session> {
    Some(Session {
        homeserver: a.base()?,
        user_id: a.user_id.clone(),
        device_id: a.device_id.clone(),
        client_id: a.client_id.clone(),
        tokens,
    })
}

fn account_of(s: &Session) -> ChatAccount {
    ChatAccount {
        homeserver: s.homeserver.to_string(),
        user_id: s.user_id.clone(),
        device_id: s.device_id.clone(),
        client_id: s.client_id.clone(),
        gone: false,
    }
}

/// Token einer Sitzung im Schlüsselbund.
#[derive(Clone)]
struct Ring {
    creds: Arc<dyn CredentialStore>,
    cache: Arc<CachedStore>,
    key: CredentialKey,
}

impl Ring {
    fn new(state: &AppState, a: &ChatAccount) -> Ring {
        Ring {
            creds: Arc::clone(&state.creds),
            cache: Arc::clone(&state.creds_cache),
            key: CredentialKey::chat(a),
        }
    }
}

impl TokenStore for Ring {
    /// Direkt aus dem Schlüsselbund, auch gesperrt.
    fn load(&self) -> Option<Tokens> {
        let t = self.cache.load_unattended(&self.key).ok()??;
        Tokens::from_json(&t)
    }

    fn save(&self, t: &Tokens) -> bool {
        self.creds.store(&self.key, &t.to_json()).is_ok()
    }
}

// -------------------------------------------------- Verbinden, Trennen

/// Beim Start der App: gesperrt, also mit den Angaben aus `chat.json`.
pub fn init(app: &AppHandle) {
    if let Ok(dir) = config_dir(app) {
        app.state::<Arc<AppState>>().chat.lock().local = Local::load(&dir);
    }
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut lock = a.state::<Arc<AppState>>().lock_gen.subscribe();
        let mut relay = relay::changes();
        loop {
            refresh(&a).await;
            let on = tokio::select! {
                r = lock.changed() => r,
                r = relay.changed() => r,
            };
            if on.is_err() {
                return;
            }
        }
    });
}

struct Wanted {
    mode: Mode,
    route: Route,
    account: ChatAccount,
    /// `None`: Das Token fehlt; eine neue Anmeldung ist nötig.
    tokens: Option<Tokens>,
}

/// Verbindung, die jetzt bestehen soll. `None`: keine.
fn wanted(app: &AppHandle, state: &AppState) -> Option<Wanted> {
    if let Ok(d) = db(state) {
        let (account, fixed) = d
            .run(|c| Ok((konto::account(c)?, autoconfig::managed(c)?.chat)))
            .ok()?;
        let on = {
            let mut i = state.chat.lock();
            i.known = account.is_some();
            let mut new = i.local.clone();
            // Die Vorgabe des Relays gilt vor der Datei.
            new.enabled = fixed.map_or(new.enabled, |f| f.enabled);
            let keep = new.enabled && new.locked && state.creds.persistent();
            new.account = account.clone().filter(|a| keep && !a.gone);
            if i.local != new {
                if let Ok(dir) = config_dir(app) {
                    let _ = crate::notify::write_json(&dir, FILE, &new);
                }
                i.local = new;
            }
            i.local.enabled
        };
        let account = account.filter(|_| on)?;
        let tokens = state.creds.load(&CredentialKey::chat(&account));
        return Some(Wanted {
            mode: Mode::Open(d.session()),
            route: route(state),
            tokens: tokens
                .ok()
                .flatten()
                .and_then(|t| Tokens::from_json(&t))
                .filter(|_| !account.gone),
            account,
        });
    }
    let account = {
        let mut i = state.chat.lock();
        i.known |= i.local.account.is_some();
        i.local
            .account
            .clone()
            .filter(|_| i.local.enabled && i.local.locked)?
    };
    if !state.creds.persistent() {
        return None;
    }
    Some(Wanted {
        mode: Mode::Locked,
        route: route(state),
        tokens: Ring::new(state, &account).load(),
        account,
    })
}

/// Verbindet oder trennt passend zu Einstellungen und Sperre.
pub async fn refresh(app: &AppHandle) {
    let state = Arc::clone(&app.state::<Arc<AppState>>());
    let _one = state.chat.switching.lock().await;
    switch(app, &state).await;
}

/// Trennt und verbindet neu, z. B. damit der Speicher aufräumt.
pub(crate) async fn restart(app: &AppHandle) {
    let state = Arc::clone(&app.state::<Arc<AppState>>());
    let _one = state.chat.switching.lock().await;
    stop(&state).await;
    crate::chat_rooms::gone(app);
    crate::chat_trust::emit(app);
    switch(app, &state).await;
}

/// Wie [`refresh`]; der Aufrufer hält `switching`.
async fn switch(app: &AppHandle, state: &Arc<AppState>) {
    // Nach einer Sperre hat der Speicher keinen Zugriff mehr. Die alte
    // Verbindung endet zuerst, damit sie erneuerte Token noch ablegen kann.
    let current = |state: &AppState| match db(state) {
        Ok(d) => Mode::Open(d.session()),
        Err(_) => Mode::Locked,
    };
    let stale = {
        let i = state.chat.lock();
        i.running.as_ref().is_some_and(|r| r.mode != current(state))
    };
    if stale {
        stop(state).await;
    }
    let (a, st) = (app.clone(), Arc::clone(state));
    // Schlüsselbund und Tresor blockieren.
    let Ok(want) = tauri::async_runtime::spawn_blocking(move || wanted(&a, &st)).await else {
        return;
    };
    let same = match (&state.chat.lock().running, &want) {
        (Some(r), Some(w)) => r.mode == w.mode && r.account == w.account && r.route.same(&w.route),
        _ => false,
    };
    if !same {
        stop(state).await;
        match want {
            Some(Wanted {
                route: Route::Blocked,
                ..
            }) => state.chat.lock().status = Status::Failed(Reason::Relay),
            Some(w) => match w.tokens.and_then(|t| session_of(&w.account, t)) {
                Some(s) => start(app, state, (w.mode, w.route), w.account, s, None),
                None => state.chat.lock().status = Status::Failed(Reason::SignedOut),
            },
            None => state.chat.lock().status = Status::Connecting,
        }
    }
    emit(app);
}

/// Beendet die Verbindung und wartet, bis sie ihre Token abgelegt hat.
async fn stop(state: &AppState) {
    let old = {
        let mut i = state.chat.lock();
        i.generation += 1;
        i.running.take()
    };
    if let Some(r) = old {
        let _ = r.stop.send(true);
        let _ = r.task.await;
    }
    state.chat.rooms.clear();
    state.chat.search.clear();
    state.chat.trust.clear();
    state.chat.files.clear();
}

/// `chat`: eben angemeldete Verbindung; sonst wird sie neu geöffnet.
fn start(
    app: &AppHandle,
    state: &Arc<AppState>,
    (mode, route): (Mode, Route),
    account: ChatAccount,
    session: Session,
    chat: Option<Arc<Chat>>,
) {
    let (stop, mut stopped) = watch::channel(false);
    let retry = Arc::new(Notify::new());
    let slot = Arc::new(Mutex::new(chat.clone()));
    let mut i = state.chat.lock();
    i.generation += 1;
    i.status = Status::Connecting;
    let generation = i.generation;
    let report = {
        let app = app.clone();
        move |s: Status| {
            let state = app.state::<Arc<AppState>>();
            {
                let mut i = state.chat.lock();
                if i.generation != generation || i.status == s {
                    return;
                }
                i.status = s;
            }
            emit(&app);
        }
    };
    let ring = Ring::new(state, &account);
    let way = route.clone();
    let (app, st) = (app.clone(), Arc::clone(state));
    let (retry2, slot2, acc) = (Arc::clone(&retry), Arc::clone(&slot), account.clone());
    let task = tauri::async_runtime::spawn(async move {
        match mode {
            Mode::Locked => {
                let news = || crate::notify::chat_while_locked(&app);
                let ask = crate::notify::wants_locked_chat(&st);
                if let Ok(net) = net(&st, way) {
                    let _ = connection::run_locked(
                        &session,
                        net,
                        &ring,
                        stopped,
                        report,
                        connection::LOCKED_TICK,
                        ask.then_some(&news as &(dyn Fn() + Sync)),
                    )
                    .await;
                } else {
                    report(Status::Failed(Reason::Start));
                }
            }
            Mode::Open(session_id) => {
                let run = async {
                    let chat = match chat {
                        Some(c) => c,
                        None => {
                            let open = || open(&st, &session, way.clone(), ring.clone());
                            match connection::prepare(&retry2, &report, open).await {
                                Some(c) => Arc::new(c),
                                None => return,
                            }
                        }
                    };
                    *slot2.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&chat));
                    let a = app.clone();
                    let on = move |x| crate::chat_rooms::announce(&a, session_id, x);
                    let alerts = || chatkern::alerts::watch(&chat, on.clone());
                    if connection::prepare(&retry2, &report, alerts)
                        .await
                        .is_none()
                    {
                        return;
                    }
                    // Läuft, solange die Verbindung besteht.
                    let list = async {
                        crate::chat_rooms::watch(&app, &chat).await;
                        std::future::pending::<()>().await
                    };
                    let search = async {
                        crate::chat_search::run(&app, &chat).await;
                        std::future::pending::<()>().await
                    };
                    let trust = async {
                        crate::chat_trust::run(&app, &chat).await;
                        std::future::pending::<()>().await
                    };
                    let end = tokio::select! {
                        e = connection::run(&chat, &retry2, report) => e,
                        () = list => return,
                        () = search => return,
                        () = trust => return,
                    };
                    if end == (End::SignedOut { keep: false }) {
                        forget_device(&st, &acc);
                        // Eigener Auftrag: `refresh` wartet auf diesen hier.
                        tauri::async_runtime::spawn(async move { refresh(&app).await });
                    }
                };
                tokio::select! {
                    _ = stopped.wait_for(|s| *s) => {}
                    _ = run => {}
                }
                slot2.lock().unwrap_or_else(|e| e.into_inner()).take();
            }
        }
    });
    i.running = Some(Running {
        mode,
        route,
        account,
        stop,
        retry,
        task,
        chat: slot,
    });
}

/// Öffnet Speicher und Verbindung mit der gespeicherten Sitzung.
async fn open(state: &AppState, s: &Session, way: Route, ring: Ring) -> chatkern::Result<Chat> {
    let vault = state.vault().ok_or(chatkern::Error::Locked)?;
    let net = net(state, way).map_err(|_| chatkern::Error::Tls)?;
    let chat = Chat::open(vault, &s.homeserver, net, crate::chat_search::limit(state)).await?;
    chat.on_new_tokens(Box::new(move |t| ring.save(t)))?;
    chat.restore(s).await?;
    Ok(chat)
}

/// Der Server hat das Gerät gelöscht: merken, damit die nächste Anmeldung mit
/// neuen Schlüsseln beginnt.
fn forget_device(state: &AppState, a: &ChatAccount) {
    let Ok(d) = db(state) else { return };
    let _ = d.run(|c| {
        if konto::account(c)?.as_ref() == Some(a) {
            let gone = ChatAccount {
                gone: true,
                ..a.clone()
            };
            konto::set_account(c, Some(&gone))?;
        }
        Ok(())
    });
    let _ = state.creds.remove(&CredentialKey::chat(a));
}

/// Beim Beenden der App: trennen, dabei erneuerte Token noch ablegen.
pub fn shutdown(state: &AppState) {
    tauri::async_runtime::block_on(async {
        let _ = tokio::time::timeout(SHUTDOWN, stop(state)).await;
    });
}

/// Nach dem Zurücksetzen des Tresors: trennen, Token und Datei löschen.
pub async fn forget(app: &AppHandle) {
    let state = Arc::clone(&app.state::<Arc<AppState>>());
    let _one = state.chat.switching.lock().await;
    let mut accounts: Vec<ChatAccount> = Vec::new();
    {
        let mut i = state.chat.lock();
        accounts.extend(i.running.as_ref().map(|r| r.account.clone()));
        accounts.extend(std::mem::take(&mut i.local).account);
        i.known = false;
        i.status = Status::Connecting;
    }
    stop(&state).await;
    for a in &accounts {
        let _ = state.creds.remove(&CredentialKey::chat(a));
    }
    if let Ok(dir) = config_dir(app) {
        for f in [FILE.to_owned(), format!("{FILE}.tmp")] {
            let _ = std::fs::remove_file(dir.join(f));
        }
    }
    emit(app);
}

// --------------------------------------------------------------- Befehle

/// Auch gesperrt.
#[tauri::command]
pub fn chat_status(state: State<'_, Arc<AppState>>) -> ChatView {
    view(&state.chat.lock())
}

#[tauri::command]
pub fn chat_retry(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    db(&state)?;
    if let Some(r) = &state.chat.lock().running {
        r.retry.notify_one();
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSettings {
    enabled: bool,
    /// Ein- und Ausschalten gibt der Relay vor.
    enabled_managed: bool,
    /// Vom Relay vorgegebener Homeserver.
    homeserver: Option<String>,
    account: Option<ChatAccountView>,
    /// Auch gesperrt verbunden.
    locked: bool,
    /// Ohne dauerhaften Schlüsselbund geht das nicht.
    locked_available: bool,
    /// Über den Relay statt direkt.
    relay: bool,
    /// Ein Relay ist eingeschaltet.
    relay_available: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChatAccountView {
    homeserver: String,
    user_id: String,
    device_id: String,
}

fn settings(state: &AppState) -> CmdResult<ChatSettings> {
    let (account, managed) = db(state)?
        .run(|c| Ok((konto::account(c)?, autoconfig::managed(c)?.chat)))
        .map_err(kern)?;
    let i = state.chat.lock();
    Ok(ChatSettings {
        enabled: i.local.enabled,
        enabled_managed: managed.is_some(),
        homeserver: managed.and_then(|m| m.homeserver),
        account: account.map(|a| ChatAccountView {
            homeserver: a.homeserver,
            user_id: a.user_id,
            device_id: a.device_id,
        }),
        locked: i.local.locked,
        locked_available: state.creds.persistent(),
        relay: i.local.relay,
        relay_available: !matches!(relay::mode(), relay::Mode::Direct),
    })
}

#[tauri::command]
pub fn chat_settings_get(state: State<'_, Arc<AppState>>) -> CmdResult<ChatSettings> {
    settings(&state)
}

fn change_local(app: &AppHandle, state: &AppState, f: impl FnOnce(&mut Local)) -> CmdResult<()> {
    let dir = config_dir(app)?;
    let mut i = state.chat.lock();
    let mut new = i.local.clone();
    f(&mut new);
    if !(new.enabled && new.locked) {
        new.account = None;
    }
    crate::notify::write_json(&dir, FILE, &new)
        .map_err(|_| "Die Einstellung konnte nicht gespeichert werden.".to_owned())?;
    i.local = new;
    Ok(())
}

/// Schaltet den Chat ein oder aus. Aus: keine Verbindung; Konto und
/// Nachrichten bleiben.
#[tauri::command]
pub async fn chat_enabled_set(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    on: bool,
) -> CmdResult<ChatSettings> {
    db(&state)?
        .run(|c| autoconfig::ensure_not_managed_chat(c))
        .map_err(kern)?;
    change_local(&app, &state, |l| l.enabled = on)?;
    if !on {
        state.chat.cancel.notify_waiters();
    }
    refresh(&app).await;
    settings(&state)
}

#[tauri::command]
pub async fn chat_locked_set(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    on: bool,
) -> CmdResult<ChatSettings> {
    db(&state)?;
    change_local(&app, &state, |l| l.locked = on)?;
    refresh(&app).await;
    settings(&state)
}

/// Verbindet über den Relay oder direkt.
#[tauri::command]
pub async fn chat_relay_set(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    on: bool,
) -> CmdResult<ChatSettings> {
    db(&state)?;
    change_local(&app, &state, |l| l.relay = on)?;
    refresh(&app).await;
    settings(&state)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatServer {
    homeserver: String,
    user: Option<String>,
    /// Anmeldung im Browser möglich.
    browser: bool,
    /// Anmeldung mit Passwort möglich.
    password: bool,
}

/// Eingabe oder, wenn vorgegeben, der Homeserver des Relays.
fn login_target(state: &AppState, input: &str) -> CmdResult<String> {
    let fixed = db(state)?
        .run(|c| Ok(autoconfig::managed(c)?.chat))
        .map_err(kern)?
        .and_then(|m| m.homeserver);
    Ok(fixed.unwrap_or_else(|| input.to_owned()))
}

/// Bricht `fut` bei Sperre oder Abbruch durch den Nutzer ab.
async fn abortable<T>(state: &AppState, fut: impl Future<Output = CmdResult<T>>) -> CmdResult<T> {
    let mut lock = state.lock_gen.subscribe();
    lock.borrow_and_update();
    db(state)?;
    tokio::select! {
        biased;
        _ = lock.changed() => Err(tresor::Error::Locked.to_string()),
        _ = state.chat.cancel.notified() => Err("Die Anmeldung wurde abgebrochen.".into()),
        r = fut => r,
    }
}

/// Findet den Homeserver zu einer Matrix-Adresse oder Domain.
#[tauri::command]
pub async fn chat_find(state: State<'_, Arc<AppState>>, input: String) -> CmdResult<ChatServer> {
    let target = login_target(&state, &input)?;
    let net = net(&state, route(&state))?;
    let s = abortable(&state, async {
        login::discover(&target, net).await.map_err(msg)
    })
    .await?;
    let typed = input.trim();
    Ok(ChatServer {
        homeserver: s.homeserver.to_string(),
        user: s
            .user
            .or_else(|| Some(typed.to_owned()).filter(|t| t.starts_with('@'))),
        browser: matches!(s.method, Method::Browser | Method::Choice),
        password: matches!(s.method, Method::Password | Method::Choice),
    })
}

/// Meldet an: mit Passwort oder, ohne, im Systembrowser. Kehrt nach der
/// Anmeldung zurück; [`chat_login_cancel`] bricht sie ab.
#[tauri::command]
pub async fn chat_login(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    homeserver: String,
    user: Option<String>,
    password: Option<String>,
) -> CmdResult<ChatSettings> {
    let password = password.map(Zeroizing::new);
    let Ok(_one) = state.chat.switching.try_lock() else {
        return Err("Eine Anmeldung läuft bereits.".into());
    };
    if !state.chat.lock().local.enabled {
        return Err("Der Chat ist ausgeschaltet.".into());
    }
    let target = login_target(&state, &homeserver)?;
    let r = sign_in(&app, &state, &target, user, password).await;
    if r.is_err() {
        // Vorher bestehende Verbindung wiederherstellen.
        switch(&app, &state).await;
    }
    r?;
    settings(&state)
}

async fn sign_in(
    app: &AppHandle,
    state: &Arc<AppState>,
    homeserver: &str,
    user: Option<String>,
    password: Option<Zeroizing<String>>,
) -> CmdResult<()> {
    let base = Url::parse(homeserver).map_err(|_| msg(chatkern::Error::InvalidServer))?;
    let old = db(state)?.run(|c| konto::account(c)).map_err(kern)?;
    if old
        .as_ref()
        .is_some_and(|a| !a.gone && a.base().as_ref() != Some(&base))
    {
        return Err("Bitte zuerst das bisherige Konto abmelden.".into());
    }
    stop(state).await;
    let old = old.filter(|a| !a.gone);
    let vault = state
        .vault()
        .ok_or_else(|| tresor::Error::Locked.to_string())?;
    if old.is_none() {
        // Reste eines abgebrochenen Abmeldens oder eines gelöschten Geräts.
        clear_store(&vault).await?;
    }
    let way = route(state);
    let net = net(state, way.clone())?;
    let (chat, session) = abortable(state, async {
        let known = old.as_ref().map(|a| Known {
            user_id: &a.user_id,
            device_id: &a.device_id,
        });
        let chat = Chat::open(vault, &base, net, crate::chat_search::limit(state))
            .await
            .map_err(msg)?;
        let s = match &password {
            Some(p) => {
                let user = user.as_deref().unwrap_or_default();
                login::with_password(&chat, user, p, known).await
            }
            None => {
                login::with_browser(&chat, user.as_deref(), known, |u| {
                    app.opener().open_url(u.as_str(), None::<&str>).is_ok()
                })
                .await
            }
        };
        Ok((chat, s.map_err(msg)?))
    })
    .await?;
    if password.is_none() {
        // Der Browser liegt vorn; zurück zur App.
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }
    let account = account_of(&session);
    if let Err(e) = keep(state, &account, &session.tokens).await {
        // Ohne gespeicherte Token wäre die Sitzung nur eine Karteileiche.
        let _ = chat.logout().await;
        return Err(e);
    }
    if let Some(o) = old.filter(|o| *o != account) {
        let _ = state.creds.remove(&CredentialKey::chat(&o));
    }
    let ring = Ring::new(state, &account);
    chat.on_new_tokens(Box::new(move |t| ring.save(t)))
        .map_err(msg)?;
    state.chat.lock().known = true;
    let mode = Mode::Open(db(state)?.session());
    start(
        app,
        state,
        (mode, way),
        account,
        session,
        Some(Arc::new(chat)),
    );
    // Trägt das Konto in `chat.json` nach.
    switch(app, state).await;
    Ok(())
}

/// Token in den Schlüsselbund, Konto in den Tresor.
async fn keep(state: &Arc<AppState>, a: &ChatAccount, t: &Tokens) -> CmdResult<()> {
    let (st, a, t) = (Arc::clone(state), a.clone(), t.to_json());
    crate::blocking(move || {
        let a = a.validate().map_err(kern)?;
        let key = CredentialKey::chat(&a);
        st.creds.store(&key, &t).map_err(kern)?;
        db(&st)?
            .run(|c| konto::set_account(c, Some(&a)))
            .map_err(|e| {
                let _ = st.creds.remove(&key);
                kern(e)
            })
    })
    .await
}

async fn clear_store(vault: &Arc<Vault>) -> CmdResult<()> {
    let v = Arc::clone(vault);
    crate::blocking(move || chatkern::clear(&v).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub fn chat_login_cancel(state: State<'_, Arc<AppState>>) {
    state.chat.cancel.notify_waiters();
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggedOut {
    settings: ChatSettings,
    /// Der Server hat die Sitzung beendet. Sonst steht das Gerät dort noch.
    confirmed: bool,
}

/// Meldet ab: Sitzung auf dem Server beenden, Token, Konto und alle
/// Chat-Daten auf diesem Gerät löschen.
#[tauri::command]
pub async fn chat_logout(app: AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<LoggedOut> {
    let Ok(_one) = state.chat.switching.try_lock() else {
        return Err("Bitte zuerst die laufende Anmeldung abschließen oder abbrechen.".into());
    };
    let account = db(&state)?
        .run(|c| konto::account(c))
        .map_err(kern)?
        .ok_or_else(|| "Es ist kein Konto angemeldet.".to_owned())?;
    let chat = {
        let i = state.chat.lock();
        i.running
            .as_ref()
            .and_then(|r| r.chat.lock().unwrap_or_else(|e| e.into_inner()).clone())
    };
    let confirmed = match &chat {
        Some(c) => c.logout().await.is_ok(),
        None => account.gone,
    };
    drop(chat);
    stop(&state).await;
    let vault = state
        .vault()
        .ok_or_else(|| tresor::Error::Locked.to_string())?;
    let st = Arc::clone(&state);
    crate::blocking(move || {
        st.creds
            .remove(&CredentialKey::chat(&account))
            .map_err(kern)?;
        db(&st)?.run(|c| konto::set_account(c, None)).map_err(kern)
    })
    .await?;
    clear_store(&vault).await?;
    switch(&app, &state).await;
    Ok(LoggedOut {
        settings: settings(&state)?,
        confirmed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> ChatAccount {
        ChatAccount {
            homeserver: "https://matrix.example.org/".into(),
            user_id: "@erika:example.org".into(),
            device_id: "GERAET1".into(),
            client_id: None,
            gone: false,
        }
    }

    /// Fehlt der gewünschte Relay, gibt es keine direkte Verbindung.
    #[test]
    fn relay_wird_nie_umgangen() {
        use relay::Mode as M;
        let blocked = |m| matches!(Route::new(true, m), Route::Blocked);
        assert!(blocked(M::Direct) && blocked(M::Blocked("Token fehlt")));
        let direct = |m| matches!(Route::new(false, m), Route::Direct);
        assert!(direct(M::Direct) && direct(M::Blocked("Token fehlt")));
        assert!(!Local::default().relay);
    }

    /// Ohne Einschalten gibt es keinen Chat, auch nicht mit Konto.
    #[test]
    fn standard_aus() {
        let mut i = Inner {
            known: true,
            ..Inner::default()
        };
        let v = view(&i);
        assert!(!v.enabled && !v.account);
        i.local.enabled = true;
        assert!(view(&i).account);
    }

    /// Der Stand für den Sperrbildschirm nennt weder Server noch Konto.
    #[test]
    fn stand_ohne_adressen() {
        let i = Inner {
            local: Local {
                enabled: true,
                locked: true,
                relay: false,
                account: Some(account()),
            },
            known: true,
            status: Status::Online,
            ..Inner::default()
        };
        let s = serde_json::to_string(&view(&i)).unwrap();
        assert!(!s.contains("example.org") && !s.contains("GERAET1"), "{s}");
        assert!(s.contains(r#""connection":{"state":"online"}"#), "{s}");
    }

    #[test]
    fn datei_wird_geprueft() {
        let dir = tempfile::tempdir().unwrap();
        let write = |s: &str| std::fs::write(dir.path().join(FILE), s).unwrap();
        assert_eq!(Local::load(dir.path()), Local::default());
        let l = Local {
            enabled: true,
            locked: true,
            relay: true,
            account: Some(account()),
        };
        write(&serde_json::to_string(&l).unwrap());
        assert_eq!(Local::load(dir.path()), l);
        write(
            r#"{"enabled":true,"account":{"homeserver":"http://matrix.example.org","userId":"@erika:example.org","deviceId":"X"}}"#,
        );
        let l = Local::load(dir.path());
        assert!(l.enabled && l.account.is_none());
        write("kaputt");
        assert_eq!(Local::load(dir.path()), Local::default());
    }

    #[test]
    fn konto_und_sitzung() {
        let t = Tokens::from_json(r#"{"access":"a"}"#).unwrap();
        let s = session_of(&account(), t).unwrap();
        assert_eq!(account_of(&s), account());
    }
}
