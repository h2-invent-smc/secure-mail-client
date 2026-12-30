//! Telefon (SIP): Anmeldung, Anrufe und Meldungen; der Kern steht in
//! `crates/telefon`.
//!
//! - SIP (UDP, TCP oder TLS) und Ton (UDP, auf Wunsch SRTP) laufen direkt
//!   zum Anbieter, auch bei eingeschaltetem Relay (Entscheidung des
//!   Inhabers).
//! - Zugang und Anrufliste liegen im Tresor, das Passwort im
//!   Schlüsselbund.
//! - Gesperrt (Entscheidung des Inhabers): Anrufe werden weiter gemeldet und
//!   lassen sich annehmen, gezeigt wird nur die Nummer, nie ein Name.
//!   Wählen, Kontakte und Anrufliste gibt es nur entsperrt. Dafür liegen in
//!   `telefon.json` im Konfigurationsordner (nur vom Kern geschrieben)
//!   Server, Benutzername und Tongeräte, kein Passwort. Ohne dauerhaften
//!   Schlüsselbund oder mit abgeschalteter Option meldet sich das Telefon
//!   beim Sperren ab; ein laufendes Gespräch wird nicht abgebrochen.
//! - Ob ein Anrufer nur Ende-zu-Ende gesprochen werden darf, steht im Tresor.
//!   Lässt es sich nicht feststellen (gesperrt, Fehler), bleibt das Mikrofon
//!   aus, bis es feststeht, die Verschlüsselung steht oder der Nutzer
//!   ausdrücklich ohne spricht. Angaben außerhalb des Tresors ändern daran
//!   nichts.
//! - Ein geänderter Server in `telefon.json` bekommt kein Passwort: Der
//!   Eintrag im Schlüsselbund ist an Server, Benutzer und Verschlüsselung
//!   gebunden.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use mailkern::autoconfig;
use mailkern::credentials::CredentialKey;
use mailkern::sip::{self, DeviceKey, HistoryEntry, PhoneContact, SipAccount, SipTransport};
use mailkern::store::{Db, VaultDb};
use serde::{Deserialize, Serialize};
use tauri::ipc::{InvokeBody, Request};
use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::{AppHandle, Emitter, Manager, State, UserAttentionType};
use telefon::audio::{Audio, DeviceList, Devices, SystemAudio, Tone};
use telefon::e2e::{E2e, Rule};
use telefon::identity::{self, Identity, Key};
use telefon::{CallRecord, Observer, Outcome, Phase, Phone, Registration, Snapshot};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::{AppState, CmdResult, qr};

/// Neuer Stand von Anmeldung oder Gespräch ([`PhoneView`]).
const EVENT_STATE: &str = "telefon-status";
/// Die Anrufliste hat sich geändert (ohne Inhalt).
const EVENT_HISTORY: &str = "telefon-anrufliste";
/// Ein Anruf ist beendet ([`EndedView`], ohne Nummer und Name).
const EVENT_ENDED: &str = "telefon-beendet";
const FILE: &str = "telefon.json";
/// Gesperrt beendete Anrufe, die beim Entsperren in den Tresor gehen.
const BACKLOG_MAX: usize = 50;
const TEST_SOUND: Duration = Duration::from_millis(2500);

// --------------------------------------------------------- telefon.json

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Local {
    /// Telefon anzeigen. Aus: nicht angemeldet, keine Anrufe.
    enabled: bool,
    /// Auch gesperrt erreichbar.
    locked: bool,
    devices: Devices,
    /// Nur gesetzt, wenn `locked` gilt.
    account: Option<SipAccount>,
}

impl Default for Local {
    fn default() -> Self {
        Local {
            enabled: true,
            locked: true,
            devices: Devices::default(),
            account: None,
        }
    }
}

impl Local {
    fn load(dir: &Path) -> Local {
        let mut l: Local = crate::notify::read_json(&dir.join(FILE));
        // Datei außerhalb des Tresors: wie Nutzereingaben prüfen.
        l.account = l.account.and_then(|a| a.validate().ok());
        let ok = |d: &Option<String>| d.as_ref().is_none_or(|s| s.len() <= 1024);
        if ![&l.devices.microphone, &l.devices.speaker, &l.devices.ringer]
            .into_iter()
            .all(ok)
        {
            l.devices = Devices::default();
        }
        l
    }
}

// -------------------------------------------------------------- Zustand

#[derive(Default)]
pub(crate) struct PhoneState {
    inner: Mutex<Inner>,
    /// Starten und Beenden nacheinander.
    switching: tokio::sync::Mutex<()>,
    /// Der Nutzer hat das Scannen gestartet: Die nächste Anfrage nach der
    /// Kamera wird erlaubt.
    camera: AtomicBool,
}

#[derive(Default)]
struct Inner {
    local: Local,
    /// Laufendes Telefon mit dem Zugang, für den es gestartet wurde.
    running: Option<(Arc<Phone>, SipAccount, Zeroizing<String>)>,
    /// Es ist ein Zugang eingerichtet, auch wenn das Telefon nicht läuft.
    known: bool,
    audio: Option<Arc<SystemAudio>>,
    events: Option<mpsc::UnboundedSender<Event>>,
    snapshot: Snapshot,
    /// Name aus den Kontakten: Anruf, Tresorsitzung, Name.
    name: Option<(u64, u64, Option<String>)>,
    /// Zuletzt angewandte Vorgabe für einen eingehenden Anruf, mit der
    /// Tresorsitzung der Prüfung (`None`: gesperrt).
    rule: Option<(u64, Option<u64>, Rule)>,
    /// Anruf und Tresorsitzung, für die Ausweis und gespeicherte Schlüssel
    /// zuletzt übergeben wurden.
    keys: Option<(u64, Option<u64>)>,
    /// Bereits gemeldeter eingehender Anruf.
    announced: Option<u64>,
    backlog: Vec<HistoryEntry>,
}

impl PhoneState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn phone(&self) -> CmdResult<Arc<Phone>> {
        self.lock()
            .running
            .as_ref()
            .map(|(p, ..)| Arc::clone(p))
            .ok_or_else(|| "Das Telefon ist nicht eingerichtet.".to_owned())
    }

    /// Tongeräte; der Thread startet erst bei Bedarf.
    fn audio(&self) -> CmdResult<Arc<SystemAudio>> {
        let mut i = self.lock();
        if let Some(a) = &i.audio {
            return Ok(Arc::clone(a));
        }
        let a = SystemAudio::start(i.local.devices.clone())
            .map(Arc::new)
            .map_err(|_| "Das Tonsystem lässt sich nicht starten.".to_owned())?;
        i.audio = Some(Arc::clone(&a));
        Ok(a)
    }
}

enum Event {
    Changed(Snapshot),
    Ended(CallRecord),
    /// Entsperrt oder gesperrt: Anzeige neu berechnen.
    Session,
}

struct Forward(mpsc::UnboundedSender<Event>);

impl Observer for Forward {
    fn changed(&self, s: &Snapshot) {
        let _ = self.0.send(Event::Changed(s.clone()));
    }
    fn ended(&self, r: &CallRecord) {
        let _ = self.0.send(Event::Ended(r.clone()));
    }
}

/// Stand für die Oberfläche. Gesperrt sind beide Namen immer leer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneView {
    /// Das Telefon ist eingeschaltet; sonst fehlt es überall.
    enabled: bool,
    configured: bool,
    /// Eingeschaltet, und ein Zugang ist eingerichtet. Nur diese Tatsache,
    /// keine Angaben dazu.
    account: bool,
    registration: Registration,
    call: Option<CallView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct CallView {
    id: u64,
    incoming: bool,
    /// Leer: unterdrückt.
    number: String,
    /// Name aus den Kontakten.
    name: Option<String>,
    /// Vom Netz gelieferter Name (nicht vertrauenswürdig).
    remote_name: Option<String>,
    phase: Phase,
    since: Option<i64>,
    muted: bool,
    /// Ton bis zum Anbieter verschlüsselt.
    encrypted: bool,
    /// Ton bis zur Gegenstelle verschlüsselt.
    e2e: E2e,
    /// Es steht nicht fest, ob der Kontakt Verschlüsselung verlangt.
    unchecked: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EndedView {
    incoming: bool,
    outcome: Outcome,
}

/// `session`: entsperrte Sitzung; ohne sie erscheint kein Name.
fn view(i: &Inner, session: Option<u64>) -> PhoneView {
    PhoneView {
        enabled: i.local.enabled,
        configured: i.running.is_some(),
        account: i.local.enabled && (i.known || i.running.is_some()),
        registration: i.snapshot.registration.clone(),
        call: i.snapshot.call.as_ref().map(|c| CallView {
            id: c.id,
            incoming: c.incoming,
            number: c.number.clone(),
            name: match (&i.name, session) {
                (Some((id, s, n)), Some(now)) if *id == c.id && *s == now => n.clone(),
                _ => None,
            },
            remote_name: c.remote_name.clone().filter(|_| session.is_some()),
            phase: c.phase,
            since: c.since,
            muted: c.muted,
            encrypted: c.encrypted,
            e2e: c.e2e.clone(),
            unchecked: c.incoming
                && !matches!(i.rule, Some((id, _, r)) if id == c.id && r != Rule::Unknown),
        }),
    }
}

fn db(state: &AppState) -> Option<VaultDb> {
    state.vault().and_then(VaultDb::new)
}

pub(crate) fn unlocked_db(state: &AppState) -> CmdResult<VaultDb> {
    db(state).ok_or_else(|| tresor::Error::Locked.to_string())
}

fn kern(e: mailkern::Error) -> String {
    e.to_string()
}

/// Führt `f` mit der entsperrten Sitzung aus, die währenddessen nicht enden
/// kann (#182), sonst mit `None`.
fn in_session<R>(state: &AppState, f: impl Fn(Option<u64>) -> R) -> R {
    if let Some(v) = state.vault()
        && let Some(s) = v.current_session()
        && let Ok(r) = v.while_session(s, || f(Some(s)))
    {
        return r;
    }
    f(None)
}

fn emit(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    in_session(&state, |s| {
        let v = view(&state.phone.lock(), s);
        let _ = app.emit(EVENT_STATE, v);
    });
}

// ------------------------------------------------------------- Meldungen

fn outcome_key(o: Outcome) -> &'static str {
    match o {
        Outcome::Answered => "answered",
        Outcome::Missed => "missed",
        Outcome::Declined => "declined",
        Outcome::Cancelled => "cancelled",
        Outcome::Busy => "busy",
        Outcome::NoAnswer => "noAnswer",
        Outcome::NotFound => "notFound",
        Outcome::Failed => "failed",
    }
}

/// Text einer Anrufmeldung: entsperrt Name und Nummer, gesperrt (`None`) nur
/// die Nummer.
fn who(number: &str, name: Option<&str>) -> String {
    match (name, number.is_empty()) {
        (Some(n), _) => format!("{} ({number})", crate::notify::short(n, 80)),
        (None, false) => number.to_owned(),
        (None, true) => "Unbekannte Nummer".into(),
    }
}

fn find_name(state: &AppState, number: &str) -> Option<(u64, Option<String>)> {
    let d = db(state)?;
    let n = d
        .run(|c| sip::names(c, &[number.to_owned()]))
        .ok()?
        .pop()
        .flatten();
    Some((d.session(), n))
}

/// Holt das Fenster nach vorn, ohne ihm die Tastatur zu geben: Wer gerade
/// tippt, soll einen Anruf nicht versehentlich annehmen.
fn raise(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_always_on_top(true);
        let _ = w.set_always_on_top(false);
        let _ = w.request_user_attention(Some(UserAttentionType::Critical));
    }
}

fn announce(app: &AppHandle, title: &str, number: &str, name: Option<(u64, Option<String>)>) {
    if let Some((session, Some(n))) = name
        && crate::notify::show_in_session(app, session, title, &who(number, Some(&n)))
    {
        return;
    }
    crate::notify::show(app, title, &who(number, None));
}

/// Verarbeitet ein Ereignis (blockierend: Tresorzugriff).
fn handle(app: &AppHandle, e: Event) {
    let state = app.state::<Arc<AppState>>();
    match e {
        Event::Changed(s) => {
            let call = s.call.as_ref().map(|c| (c.id, c.number.clone()));
            let ringing = s
                .call
                .as_ref()
                .is_some_and(|c| c.incoming && c.phase == Phase::Incoming);
            state.phone.lock().snapshot = s;
            let Some((id, number)) = call else {
                let mut i = state.phone.lock();
                (i.name, i.rule, i.keys) = (None, None, None);
                drop(i);
                emit(app);
                return;
            };
            // Vor dem Namen und unabhängig davon.
            apply_rule(&state);
            apply_keys(&state);
            let name = resolve(&state, id, &number);
            emit(app);
            let new = {
                let mut i = state.phone.lock();
                let new = ringing && i.announced != Some(id);
                if new {
                    i.announced = Some(id);
                }
                new
            };
            if new {
                raise(app);
                announce(app, "Eingehender Anruf", &number, name);
            }
        }
        Event::Ended(r) => {
            let entry = HistoryEntry {
                incoming: r.incoming,
                number: r.number.clone(),
                remote_name: r.remote_name,
                at: r.at,
                seconds: r.seconds,
                outcome: outcome_key(r.outcome).into(),
            };
            {
                let mut i = state.phone.lock();
                i.backlog.push(entry);
                if i.backlog.len() > BACKLOG_MAX {
                    i.backlog.remove(0);
                }
            }
            flush(app, &state);
            let _ = app.emit(
                EVENT_ENDED,
                EndedView {
                    incoming: r.incoming,
                    outcome: r.outcome,
                },
            );
            if r.incoming && r.outcome == Outcome::Missed {
                let name = find_name(&state, &r.number);
                announce(app, "Verpasster Anruf", &r.number, name);
            }
        }
        Event::Session => {
            let call = {
                let i = state.phone.lock();
                i.snapshot.call.as_ref().map(|c| (c.id, c.number.clone()))
            };
            apply_rule(&state);
            apply_keys(&state);
            if let Some((id, number)) = call {
                resolve(&state, id, &number);
            }
            flush(app, &state);
            emit(app);
        }
    }
}

/// Name zum laufenden Anruf, je Anruf und Sitzung einmal gesucht.
fn resolve(state: &AppState, id: u64, number: &str) -> Option<(u64, Option<String>)> {
    let session = db(state)?.session();
    if let Some((i, s, n)) = &state.phone.lock().name
        && (*i, *s) == (id, session)
    {
        return Some((session, n.clone()));
    }
    let (session, name) = find_name(state, number)?;
    state.phone.lock().name = Some((id, session, name.clone()));
    Some((session, name))
}

/// Muss mit dieser Nummer verschlüsselt gesprochen werden? Lässt es sich
/// nicht feststellen, gilt ja.
fn wants_e2e(d: &VaultDb, number: &str) -> bool {
    d.run(|c| sip::wants_e2e(c, number)).unwrap_or(true)
}

/// Vorgabe für einen Anrufer. Gesperrt (`None`) oder nach einem Fehler steht
/// sie nicht fest.
fn rule_for(d: Option<&VaultDb>, number: &str) -> Rule {
    match d.map(|d| d.run(|c| sip::wants_e2e(c, number))) {
        Some(Ok(true)) => Rule::Required,
        Some(Ok(false)) => Rule::Open,
        Some(Err(_)) | None => Rule::Unknown,
    }
}

/// Gilt `new` nach `old`? Eine festgestellte Pflicht bleibt für den ganzen
/// Anruf; ein Ergebnis wird nicht wieder ungewiss. Unverändert Ungewisses
/// zählt nicht erneut, sonst nähme es dem Nutzer seine Entscheidung.
fn supersedes(old: Option<Rule>, new: Rule) -> bool {
    match (old, new) {
        (None, _) => true,
        (Some(Rule::Required), _) | (_, Rule::Unknown) => false,
        (Some(o), n) => o != n,
    }
}

/// Bestimmt, was für den laufenden eingehenden Anruf gilt, je Sitzung einmal;
/// nach einem Fehler bei jedem Ereignis erneut. Bis dahin hält das Telefon
/// das Mikrofon von sich aus an. Bei ausgehenden steht es beim Wählen fest.
fn apply_rule(state: &AppState) {
    let (id, number, old) = {
        let i = state.phone.lock();
        let Some(c) = i.snapshot.call.as_ref().filter(|c| c.incoming) else {
            return;
        };
        let old = i.rule.filter(|(id, ..)| *id == c.id);
        (c.id, c.number.clone(), old)
    };
    let d = db(state);
    let session = d.as_ref().map(|d| d.session());
    if old.is_some_and(|(_, s, r)| s == session && r != Rule::Unknown) {
        return;
    }
    let new = rule_for(d.as_ref(), &number);
    let Ok(p) = state.phone.phone() else { return };
    let old = old.map(|(.., r)| r);
    let now = if supersedes(old, new) {
        p.rule(id, new);
        new
    } else {
        old.unwrap_or(new)
    };
    state.phone.lock().rule = Some((id, session, now));
}

/// Eigener Ausweis; beim ersten Mal neu.
fn own_identity(d: &VaultDb) -> CmdResult<Identity> {
    let s = d
        .run(|c| sip::identity(c, || Identity::generate().secret()))
        .map_err(kern)?;
    // Beschädigt: nicht stillschweigend ersetzen, sonst warnt die App bei
    // allen Gegenseiten.
    Identity::from_secret(&s).ok_or_else(|| "Der Telefon-Schlüssel ist beschädigt.".to_owned())
}

/// Gespeicherte Schlüssel zu einer Nummer; `None`: nicht lesbar.
fn known_keys(d: &VaultDb, number: &str) -> Option<Vec<Key>> {
    d.run(|c| sip::keys_for(c, number))
        .ok()?
        .iter()
        .map(|t| identity::from_text(t))
        .collect()
}

/// Gibt dem laufenden Anruf Ausweis und gespeicherte Schlüssel, je Sitzung
/// einmal, nach einem Fehler erneut. Gesperrt nimmt es den Ausweis zurück.
fn apply_keys(state: &AppState) {
    let (id, number, old) = {
        let i = state.phone.lock();
        let Some(c) = &i.snapshot.call else { return };
        (c.id, c.number.clone(), i.keys)
    };
    let d = db(state);
    let now = (id, d.as_ref().map(|d| d.session()));
    if old == Some(now) {
        return;
    }
    let Ok(p) = state.phone.phone() else { return };
    let (own, known) = match &d {
        Some(d) => (own_identity(d).ok(), known_keys(d, &number)),
        None => (None, None),
    };
    let done = d.is_none() || (own.is_some() && known.is_some());
    p.identify(id, own.map(Arc::new), known);
    state.phone.lock().keys = done.then_some(now);
}

/// Anfragen der Oberfläche nach Geräten. Die Kamera gibt es nur im
/// Hauptfenster, je Start des Scannens einmal; Mikrofon und Bildschirm nie
/// (das Telefon nimmt den Ton im Kern auf).
pub(crate) fn permission(app: &AppHandle, label: &str, kind: PermissionKind) -> PermissionResponse {
    let camera = app
        .try_state::<Arc<AppState>>()
        .is_some_and(|s| label == "main" && s.phone.camera.load(Ordering::SeqCst));
    let r = decide(kind, camera);
    if r == PermissionResponse::Allow
        && let Some(s) = app.try_state::<Arc<AppState>>()
    {
        s.phone.camera.store(false, Ordering::SeqCst);
    }
    r
}

fn decide(kind: PermissionKind, camera: bool) -> PermissionResponse {
    match kind {
        PermissionKind::Camera if camera => PermissionResponse::Allow,
        PermissionKind::Camera | PermissionKind::Microphone | PermissionKind::DisplayCapture => {
            PermissionResponse::Deny
        }
        _ => PermissionResponse::Default,
    }
}

/// Schreibt beendete Anrufe in den Tresor; gesperrt bleiben sie im Speicher.
fn flush(app: &AppHandle, state: &AppState) {
    let Some(d) = db(state) else { return };
    let new = std::mem::take(&mut state.phone.lock().backlog);
    if new.is_empty() {
        return;
    }
    if d.run(|c| sip::add_history(c, new.clone())).is_ok() {
        let _ = app.emit(EVENT_HISTORY, ());
    } else {
        state.phone.lock().backlog.extend(new);
    }
}

// ------------------------------------------------------ Starten, Beenden

/// Beim Start der App: gesperrt, also mit den Angaben aus `telefon.json`.
pub fn init(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    let (tx, mut rx) = mpsc::unbounded_channel();
    {
        let mut i = state.phone.lock();
        if let Ok(dir) = crate::appdirs::config(app) {
            i.local = Local::load(&dir);
        }
        i.events = Some(tx);
    }
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(e) = rx.recv().await {
            let ended = matches!(e, Event::Ended(_));
            let b = a.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || handle(&b, e)).await;
            // Nach dem Gespräch gilt eine zurückgestellte Abmeldung.
            if ended {
                refresh_later(&a);
            }
        }
    });
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut lock = a.state::<Arc<AppState>>().lock_gen.subscribe();
        refresh(&a).await;
        while lock.changed().await.is_ok() {
            session_changed(&a);
            refresh_later(&a);
        }
    });
}

fn refresh_later(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh(&app).await });
}

fn session_changed(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    let i = state.phone.lock();
    if let Some(tx) = &i.events {
        let _ = tx.send(Event::Session);
    }
}

/// Nach dem Entsperren: Namen nachtragen, Anrufe sichern.
pub fn unlocked(app: &AppHandle) {
    session_changed(app);
}

/// Zugang, mit dem das Telefon jetzt laufen soll. `None`: aus.
fn wanted(app: &AppHandle, state: &AppState) -> Option<(SipAccount, Zeroizing<String>)> {
    if let Some(d) = db(state) {
        let (account, fixed) = d
            .run(|c| Ok((sip::account(c)?, autoconfig::managed(c)?.phone)))
            .ok()?;
        let dir = crate::appdirs::config(app).ok();
        {
            let mut i = state.phone.lock();
            i.known = account.is_some();
            let mut new = i.local.clone();
            // Die Vorgabe des Relays gilt vor der Datei.
            new.enabled = fixed.unwrap_or(new.enabled);
            let keep = new.enabled && new.locked && state.creds.persistent();
            new.account = account.clone().filter(|_| keep);
            if i.local != new {
                i.local = new;
                if let Some(dir) = dir {
                    let _ = crate::notify::write_json(&dir, FILE, &i.local);
                }
            }
        }
        let a = account.filter(|_| state.phone.lock().local.enabled)?;
        let p = state.creds.load(&CredentialKey::sip(&a)).ok()??;
        return Some((a, p));
    }
    // Bei ausgeschaltetem Telefon steht nach einem Neustart nichts in der
    // Datei; dann bleibt es bis zum Entsperren unbekannt.
    {
        let mut i = state.phone.lock();
        i.known |= i.local.account.is_some();
    }
    if !state.creds.persistent() {
        return None;
    }
    let a = {
        let i = state.phone.lock();
        i.local
            .account
            .clone()
            .filter(|_| i.local.locked && i.local.enabled)?
    };
    let p = state
        .creds_cache
        .load_unattended(&CredentialKey::sip(&a))
        .ok()??;
    Some((a, p))
}

/// Startet, beendet oder wechselt das Telefon passend zu Einstellungen und
/// Sperre.
pub async fn refresh(app: &AppHandle) {
    let state = Arc::clone(&app.state::<Arc<AppState>>());
    let _one = state.phone.switching.lock().await;
    let (a, st) = (app.clone(), Arc::clone(&state));
    let shown = |i: &Inner| (i.local.enabled, i.known);
    let before = shown(&state.phone.lock());
    // Schlüsselbund und Tresor blockieren.
    let Ok(want) = tauri::async_runtime::spawn_blocking(move || wanted(&a, &st)).await else {
        return;
    };
    // Vor dem eigenen Mutex: `in_session` nimmt erst den des Tresors.
    let locked = state.vault().is_some() && db(&state).is_none();
    let old = {
        let mut i = state.phone.lock();
        let same = match (&i.running, &want) {
            (Some((_, a, p)), Some((b, q))) => a == b && p == q,
            (None, None) => true,
            _ => false,
        };
        // Ein Gespräch endet nicht durch die Sperre; danach folgt ein
        // weiterer Aufruf.
        let talking = locked
            && want.is_none()
            && i.running.is_some()
            && i.snapshot
                .call
                .as_ref()
                .is_some_and(|c| c.phase != Phase::Incoming);
        let changed = shown(&i) != before;
        if same || talking {
            drop(i);
            if changed {
                emit(app);
            }
            return;
        }
        i.running.take()
    };
    if let Some((p, ..)) = old {
        p.stop().await;
    }
    if let Some((account, password)) = want {
        start(&state, account, password);
    }
    emit(app);
}

fn start(state: &AppState, account: SipAccount, password: Zeroizing<String>) {
    let Ok(audio) = state.phone.audio() else {
        return;
    };
    let transport = match account.transport {
        SipTransport::Udp => telefon::Transport::Udp,
        SipTransport::Tcp => telefon::Transport::Tcp,
        SipTransport::Tls => match mailkern::tls::client_config(&mailkern::tls::Trust::Platform) {
            Ok(c) => telefon::Transport::Tls(c),
            // Ohne Zertifikatsprüfung keine Verbindung, auch keine andere.
            Err(_) => return,
        },
    };
    let mut i = state.phone.lock();
    let Some(tx) = i.events.clone() else { return };
    let a = telefon::Account {
        server: account.server.clone(),
        port: account.port,
        transport,
        srtp: account.srtp,
        domain: account.domain.clone(),
        username: account.username.clone(),
        auth_username: account.auth_username.clone(),
        password: password.clone(),
        display_name: account.display_name.clone(),
    };
    let audio: Arc<dyn Audio> = audio;
    let phone = Phone::start(a, audio, Arc::new(Forward(tx)));
    i.running = Some((Arc::new(phone), account, password));
}

/// Beim Beenden der App: auflegen und abmelden.
pub fn shutdown(state: &AppState) {
    let old = state.phone.lock().running.take();
    if let Some((p, ..)) = old {
        tauri::async_runtime::block_on(async move { p.stop().await });
    }
}

/// Gespeichertes Passwort für geänderte Angaben. Server, Benutzer und TLS
/// müssen gleich bleiben; nur SRTP darf entsperrt ohne neue Eingabe wechseln.
fn stored_password(state: &AppState, new: &SipAccount) -> CmdResult<Option<Zeroizing<String>>> {
    let old = unlocked_db(state)?.run(|c| sip::account(c)).map_err(kern)?;
    let key = match old {
        Some(o) if same_login(&o, new) => CredentialKey::sip(&o),
        _ => CredentialKey::sip(new),
    };
    state.creds.load(&key).map_err(kern)
}

fn same_login(old: &SipAccount, new: &SipAccount) -> bool {
    let key = |a: &SipAccount| {
        CredentialKey::sip(&SipAccount {
            srtp: false,
            ..a.clone()
        })
    };
    key(old) == key(new)
}

/// Speichert einen Zugang (Einstellungen oder Relay) samt Passwort.
pub(crate) fn save_account(
    state: &AppState,
    account: &SipAccount,
    password: &str,
) -> CmdResult<()> {
    let d = unlocked_db(state)?;
    sip::check_password(password).map_err(kern)?;
    let old = d.run(|c| sip::account(c)).map_err(kern)?;
    let key = CredentialKey::sip(account);
    state.creds.store(&key, password).map_err(kern)?;
    d.run(|c| sip::set_account(c, Some(account)))
        .map_err(kern)?;
    if let Some(k) = old.map(|o| CredentialKey::sip(&o)).filter(|k| *k != key) {
        let _ = state.creds.remove(&k);
    }
    Ok(())
}

/// Entfernt Zugang und Passwort (Einstellungen oder Wipe); die Anrufliste
/// bleibt.
pub(crate) fn delete_account(state: &AppState) -> CmdResult<()> {
    let d = unlocked_db(state)?;
    if let Some(a) = d.run(|c| sip::account(c)).map_err(kern)? {
        state.creds.remove(&CredentialKey::sip(&a)).map_err(kern)?;
        d.run(|c| sip::set_account(c, None)).map_err(kern)?;
    }
    Ok(())
}

/// Nach dem Zurücksetzen des Tresors: Telefon beenden, Passwort und Datei
/// löschen.
pub async fn forget(app: &AppHandle) {
    let state = Arc::clone(&app.state::<Arc<AppState>>());
    let _one = state.phone.switching.lock().await;
    let (old, file) = {
        let mut i = state.phone.lock();
        i.backlog.clear();
        i.name = None;
        i.known = false;
        let file = std::mem::take(&mut i.local).account;
        (i.running.take(), file)
    };
    let mut known: Vec<SipAccount> = file.into_iter().collect();
    if let Some((p, a, _)) = old {
        p.stop().await;
        known.push(a);
    }
    for a in &known {
        let _ = state.creds.remove(&CredentialKey::sip(a));
    }
    if let Ok(dir) = crate::appdirs::config(app) {
        for f in [FILE.to_owned(), format!("{FILE}.tmp")] {
            let _ = std::fs::remove_file(dir.join(f));
        }
    }
    emit(app);
}

// ------------------------------------------- Befehle, auch gesperrt

#[tauri::command]
pub fn phone_status(state: State<'_, Arc<AppState>>) -> PhoneView {
    in_session(&state, |s| view(&state.phone.lock(), s))
}

#[tauri::command]
pub async fn phone_answer(state: State<'_, Arc<AppState>>, id: u64) -> CmdResult<()> {
    let p = state.phone.phone()?;
    p.answer(id).await
}

/// Auflegen, abbrechen oder ablehnen.
#[tauri::command]
pub fn phone_hangup(state: State<'_, Arc<AppState>>, id: u64) -> CmdResult<()> {
    state.phone.phone()?.hangup(id);
    Ok(())
}

#[tauri::command]
pub fn phone_mute(state: State<'_, Arc<AppState>>, id: u64, on: bool) -> CmdResult<()> {
    state.phone.phone()?.mute(id, on);
    Ok(())
}

/// Fragt die Gegenseite nach Ende-zu-Ende-Verschlüsselung oder stimmt ihrer
/// Anfrage zu.
#[tauri::command]
pub fn phone_secure(state: State<'_, Arc<AppState>>, id: u64) -> CmdResult<()> {
    state.phone.phone()?.secure(id);
    Ok(())
}

/// Lehnt die Anfrage der Gegenseite ab; das Gespräch läuft unverändert.
#[tauri::command]
pub fn phone_e2e_decline(state: State<'_, Arc<AppState>>, id: u64) -> CmdResult<()> {
    state.phone.phone()?.decline(id);
    Ok(())
}

/// Ergebnis des Vergleichs für den angezeigten Code. Abweichend: Das
/// Mikrofon bleibt bis zum Ende des Gesprächs aus.
#[tauri::command]
pub fn phone_e2e_compared(
    state: State<'_, Arc<AppState>>,
    id: u64,
    code: String,
    same: bool,
) -> CmdResult<()> {
    state.phone.phone()?.compared(id, code, same);
    Ok(())
}

/// Verschlüsselt sprechen, obwohl sich die Gegenseite nicht mit dem
/// gespeicherten Schlüssel ausgewiesen hat; danach den Code vergleichen.
#[tauri::command]
pub fn phone_e2e_proceed(state: State<'_, Arc<AppState>>, id: u64, code: String) -> CmdResult<()> {
    state.phone.phone()?.proceed(id, code);
    Ok(())
}

/// Bewusst unverschlüsselt weitersprechen.
#[tauri::command]
pub fn phone_unsecured(state: State<'_, Arc<AppState>>, id: u64) -> CmdResult<()> {
    state.phone.phone()?.release(id);
    Ok(())
}

/// Ton einer Taste im laufenden Gespräch.
#[tauri::command]
pub async fn phone_key(state: State<'_, Arc<AppState>>, id: u64, key: char) -> CmdResult<()> {
    let p = state.phone.phone()?;
    p.key(id, key).await
}

// ----------------------------------------------- Befehle, nur entsperrt

#[tauri::command]
pub async fn phone_dial(state: State<'_, Arc<AppState>>, number: String) -> CmdResult<()> {
    let d = unlocked_db(&state)?;
    let n = sip::dialable(&number).map_err(kern)?;
    let p = state.phone.phone()?;
    let secure = wants_e2e(&d, &n);
    p.dial(&n, secure).await
}

/// Mit diesem Kontakt nur Ende-zu-Ende verschlüsselt sprechen?
#[tauri::command]
pub fn phone_contact_e2e_get(state: State<'_, Arc<AppState>>, id: i64) -> CmdResult<bool> {
    unlocked_db(&state)?
        .run(|c| sip::contact_e2e(c, id))
        .map_err(kern)
}

#[tauri::command]
pub fn phone_contact_e2e_set(state: State<'_, Arc<AppState>>, id: i64, on: bool) -> CmdResult<()> {
    unlocked_db(&state)?
        .run(|c| sip::set_contact_e2e(c, id, on))
        .map_err(kern)
}

/// Eigener öffentlicher Schlüssel als QR-Code und Text.
#[tauri::command]
pub fn phone_key_own(state: State<'_, Arc<AppState>>) -> CmdResult<qr::Code> {
    let own = own_identity(&unlocked_db(&state)?)?;
    identity::to_text(&own.key())
        .and_then(|t| qr::draw(&t))
        .ok_or_else(|| "Der QR-Code lässt sich nicht erstellen.".to_owned())
}

/// Gespeicherte Geräte eines Kontakts.
#[tauri::command]
pub fn phone_contact_keys(state: State<'_, Arc<AppState>>, id: i64) -> CmdResult<Vec<DeviceKey>> {
    unlocked_db(&state)?
        .run(|c| sip::contact_keys(c, id))
        .map_err(kern)
}

/// Prüft einen gescannten oder eingefügten Code und speichert ihn beim
/// Kontakt.
fn add_key(d: &VaultDb, id: i64, text: &str, now: i64) -> CmdResult<Vec<DeviceKey>> {
    let key = identity::from_text(text)
        .ok_or_else(|| "Das ist kein Telefon-Schlüssel des Secure Mail Client.".to_owned())?;
    if own_identity(d)?.key() == key {
        return Err("Das ist dein eigener Schlüssel. Gebraucht wird der des Kontakts.".into());
    }
    let text = identity::to_text(&key).ok_or("Interner Fehler.")?;
    d.run(|c| {
        sip::add_contact_key(c, id, &text, now)?;
        sip::contact_keys(c, id)
    })
    .map_err(kern)
}

#[tauri::command]
pub fn phone_contact_key_add(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    id: i64,
    text: String,
) -> CmdResult<Vec<DeviceKey>> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let all = add_key(&unlocked_db(&state)?, id, &text, now)?;
    keys_changed(&app, &state);
    Ok(all)
}

#[tauri::command]
pub fn phone_contact_key_remove(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    id: i64,
    key: String,
) -> CmdResult<Vec<DeviceKey>> {
    let all = unlocked_db(&state)?
        .run(|c| {
            sip::remove_contact_key(c, id, &key)?;
            sip::contact_keys(c, id)
        })
        .map_err(kern)?;
    keys_changed(&app, &state);
    Ok(all)
}

/// Gilt auch für ein laufendes Gespräch.
fn keys_changed(app: &AppHandle, state: &AppState) {
    state.phone.lock().keys = None;
    session_changed(app);
}

/// Vor und nach dem Scannen: erlaubt der Oberfläche die Kamera einmal.
#[tauri::command]
pub fn phone_camera(state: State<'_, Arc<AppState>>, on: bool) -> CmdResult<()> {
    if on {
        unlocked_db(&state)?;
    }
    state.phone.camera.store(on, Ordering::SeqCst);
    Ok(())
}

/// Sucht einen Telefon-Schlüssel im Kamerabild: Graustufen im Rumpf, Maße
/// in den Köpfen `width` und `height`. Das Bild wird nicht gespeichert.
#[tauri::command]
pub async fn phone_qr_read(
    state: State<'_, Arc<AppState>>,
    request: Request<'_>,
) -> CmdResult<Option<String>> {
    unlocked_db(&state)?;
    let bad = || "Das Kamerabild lässt sich nicht lesen.".to_owned();
    let InvokeBody::Raw(gray) = request.body() else {
        return Err(bad());
    };
    let edge = |name: &str| -> CmdResult<usize> {
        let v = request.headers().get(name).and_then(|v| v.to_str().ok());
        v.and_then(|v| v.parse().ok()).ok_or_else(bad)
    };
    let (w, h) = (edge("width")?, edge("height")?);
    if w.checked_mul(h) != Some(gray.len()) {
        return Err(bad());
    }
    let gray = gray.clone();
    crate::blocking(move || Ok(qr::read(w, h, &gray))).await
}

#[tauri::command]
pub fn phone_retry(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    unlocked_db(&state)?;
    state.phone.phone()?.retry();
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneSettings {
    enabled: bool,
    /// Ein- und Ausschalten gibt der Relay vor.
    enabled_managed: bool,
    account: Option<SipAccount>,
    /// Vom Relay vorgegeben: nicht änderbar.
    managed: bool,
    /// Auch gesperrt erreichbar.
    locked: bool,
    /// Ohne dauerhaften Schlüsselbund geht das nicht.
    locked_available: bool,
    devices: Devices,
}

#[tauri::command]
pub fn phone_settings_get(state: State<'_, Arc<AppState>>) -> CmdResult<PhoneSettings> {
    let (account, managed) = unlocked_db(&state)?
        .run(|c| Ok((sip::account(c)?, autoconfig::managed(c)?)))
        .map_err(kern)?;
    let i = state.phone.lock();
    Ok(PhoneSettings {
        enabled: i.local.enabled,
        enabled_managed: managed.phone.is_some(),
        managed: managed.sip && account.is_some(),
        account,
        locked: i.local.locked,
        locked_available: state.creds.persistent(),
        devices: i.local.devices.clone(),
    })
}

/// Speichert den Zugang. Ohne Passwort bleibt das bisherige, sofern Server
/// und Benutzer gleich sind.
#[tauri::command]
pub async fn phone_account_save(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account: SipAccount,
    password: Option<String>,
) -> CmdResult<PhoneSettings> {
    let password = password.filter(|p| !p.is_empty()).map(Zeroizing::new);
    let st = Arc::clone(&state);
    crate::blocking(move || {
        unlocked_db(&st)?
            .run(|c| autoconfig::ensure_not_managed_sip(c))
            .map_err(kern)?;
        let account = account.validate().map_err(kern)?;
        let password = match password {
            Some(p) => p,
            None => stored_password(&st, &account)?
                .ok_or_else(|| "Bitte das SIP-Passwort eingeben.".to_owned())?,
        };
        save_account(&st, &account, &password)
    })
    .await?;
    refresh(&app).await;
    phone_settings_get(state)
}

#[tauri::command]
pub async fn phone_account_remove(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> CmdResult<PhoneSettings> {
    let st = Arc::clone(&state);
    crate::blocking(move || {
        unlocked_db(&st)?
            .run(|c| autoconfig::ensure_not_managed_sip(c))
            .map_err(kern)?;
        delete_account(&st)
    })
    .await?;
    refresh(&app).await;
    phone_settings_get(state)
}

/// Blendet das Telefon ein oder aus. Aus: Es meldet sich beim Anbieter ab;
/// Zugang und Anrufliste bleiben.
#[tauri::command]
pub async fn phone_enabled_set(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    on: bool,
) -> CmdResult<PhoneSettings> {
    unlocked_db(&state)?
        .run(|c| autoconfig::ensure_not_managed_phone(c))
        .map_err(kern)?;
    let dir = crate::appdirs::config(&app).map_err(|_| "Interner Fehler.".to_owned())?;
    {
        let mut i = state.phone.lock();
        let mut new = i.local.clone();
        new.enabled = on;
        if !on {
            new.account = None;
        }
        crate::notify::write_json(&dir, FILE, &new)
            .map_err(|_| "Die Einstellung konnte nicht gespeichert werden.".to_owned())?;
        i.local = new;
    }
    refresh(&app).await;
    emit(&app);
    phone_settings_get(state)
}

/// Tongeräte und Verhalten im gesperrten Zustand (auch bei Vorgabe durch den
/// Relay frei wählbar).
#[tauri::command]
pub async fn phone_local_set(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    locked: bool,
    devices: Devices,
) -> CmdResult<PhoneSettings> {
    unlocked_db(&state)?;
    let dir = crate::appdirs::config(&app).map_err(|_| "Interner Fehler.".to_owned())?;
    {
        let mut i = state.phone.lock();
        i.local.locked = locked;
        i.local.devices = devices.clone();
        if !locked {
            i.local.account = None;
        }
        crate::notify::write_json(&dir, FILE, &i.local)
            .map_err(|_| "Die Einstellung konnte nicht gespeichert werden.".to_owned())?;
        if let Some(a) = &i.audio {
            a.set_devices(devices);
        }
    }
    refresh(&app).await;
    phone_settings_get(state)
}

#[tauri::command]
pub async fn phone_devices(state: State<'_, Arc<AppState>>) -> CmdResult<DeviceList> {
    unlocked_db(&state)?;
    let audio = state.phone.audio()?;
    crate::blocking(move || Ok(audio.list())).await
}

/// Spielt kurz den Klingelton über das gewählte Gerät.
#[tauri::command]
pub async fn phone_test_sound(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    unlocked_db(&state)?;
    let busy = || state.phone.lock().snapshot.call.is_some();
    if busy() {
        return Err("Während eines Anrufs nicht möglich.".into());
    }
    let audio = state.phone.audio()?;
    audio.tone(Some(Tone::Ring));
    tokio::time::sleep(TEST_SOUND).await;
    // Kam inzwischen ein Anruf, gehört der Ton ihm.
    if !busy() {
        audio.tone(None);
    }
    Ok(())
}

#[tauri::command]
pub async fn phone_contacts(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<PhoneContact>> {
    let d = unlocked_db(&state)?;
    crate::blocking(move || d.run(|c| sip::contacts(c)).map_err(kern)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    #[serde(flatten)]
    entry: HistoryEntry,
    /// Name aus den Kontakten (aktueller Stand).
    name: Option<String>,
}

#[tauri::command]
pub async fn phone_history(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<HistoryRow>> {
    let d = unlocked_db(&state)?;
    crate::blocking(move || {
        d.run(|c| {
            let h = sip::history(c)?;
            let numbers: Vec<String> = h.iter().map(|e| e.number.clone()).collect();
            let names = sip::names(c, &numbers)?;
            Ok(h.into_iter()
                .zip(names)
                .map(|(entry, name)| HistoryRow { entry, name })
                .collect())
        })
        .map_err(kern)
    })
    .await
}

#[tauri::command]
pub fn phone_history_clear(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    unlocked_db(&state)?
        .run(|c| sip::clear_history(c))
        .map_err(kern)
}

#[cfg(test)]
mod tests {
    use super::*;
    use telefon::CallInfo;

    fn ringing() -> Inner {
        Inner {
            snapshot: Snapshot {
                registration: Registration::Online,
                call: Some(CallInfo {
                    id: 7,
                    incoming: true,
                    number: "+4930123456".into(),
                    remote_name: Some("Erika Netz".into()),
                    phase: Phase::Incoming,
                    since: None,
                    muted: false,
                    encrypted: false,
                    e2e: E2e::Off,
                }),
            },
            name: Some((7, 3, Some("Erika Muster".into()))),
            ..Default::default()
        }
    }

    /// Ohne neue Eingabe geht das Passwort nie an andere Ziele und nie von
    /// TLS auf eine unverschlüsselte Verbindung.
    #[test]
    fn passwort_nur_fuer_gleiche_verbindung() {
        let tls = SipAccount {
            server: "sip.example.org".into(),
            port: 5061,
            transport: SipTransport::Tls,
            srtp: true,
            domain: None,
            username: "200".into(),
            auth_username: None,
            display_name: None,
        };
        let with = |f: fn(&mut SipAccount)| {
            let mut a = tls.clone();
            f(&mut a);
            a
        };
        assert!(same_login(&tls, &with(|a| a.srtp = false)));
        for a in [
            with(|a| (a.transport, a.srtp) = (SipTransport::Udp, false)),
            with(|a| (a.transport, a.srtp) = (SipTransport::Tcp, false)),
            with(|a| a.port = 5060),
            with(|a| a.server = "sip.example.com".into()),
            with(|a| a.username = "201".into()),
        ] {
            assert!(!same_login(&tls, &a), "{a:?}");
            assert_ne!(CredentialKey::sip(&tls), CredentialKey::sip(&a));
        }
        // Gesperrt gilt die Datei außerhalb des Tresors: Dort abgeschaltetes
        // SRTP findet kein Passwort.
        let off = with(|a| a.srtp = false);
        assert_ne!(CredentialKey::sip(&tls), CredentialKey::sip(&off));
        // Bisherige Einträge im Schlüsselbund gelten weiter.
        let udp = with(|a| (a.transport, a.srtp, a.port) = (SipTransport::Udp, false, 5060));
        assert_eq!(
            CredentialKey::sip(&udp).as_str(),
            "sip/sip.example.org:5060//200/"
        );
    }

    /// Gesperrt erscheint die Nummer, aber weder der Name aus den Kontakten
    /// noch der aus dem Netz.
    #[test]
    fn gesperrt_ohne_namen() {
        let i = ringing();
        let open = view(&i, Some(3)).call.unwrap();
        assert_eq!(open.name.as_deref(), Some("Erika Muster"));
        for v in [view(&i, None), view(&i, Some(4))] {
            assert_eq!(v.call.as_ref().unwrap().name, None);
        }
        let s = serde_json::to_string(&view(&i, None)).unwrap();
        assert!(s.contains("+4930123456") && !s.contains("Erika"), "{s}");
        // Der Name gilt nur für den Anruf, zu dem er gesucht wurde.
        let mut i = ringing();
        i.snapshot.call.as_mut().unwrap().id = 8;
        assert_eq!(view(&i, Some(3)).call.unwrap().name, None);
    }

    /// Kontakt 1 (030 123456) verlangt Verschlüsselung, Kontakt 2 (030 777)
    /// nicht.
    fn vault(dir: &Path) -> (Arc<tresor::Vault>, String) {
        let password = testserver::random_secret();
        let v = tresor::Vault::create(&dir.join("t"), &password, tresor::KdfParams::RECOMMENDED);
        let v = Arc::new(v.unwrap());
        let d = VaultDb::new(Arc::clone(&v)).unwrap();
        d.run(|c| {
            let book = "INSERT INTO dav_accounts (id, name, url, username) VALUES ('k', '', '', '');
                 INSERT INTO dav_collections (id, account_id, kind, href, name)
                 VALUES (1, 'k', 'addressbook', '', '');";
            c.execute_batch(book)?;
            for (id, tel) in [(1, "030 123456"), (2, "030 777")] {
                let raw = format!(
                    "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u{id}\r\nFN:Test {id}\r\nTEL:{tel}\r\nEND:VCARD\r\n"
                );
                c.execute(
                    "INSERT INTO dav_items (id, collection_id, href, raw) VALUES (?1, 1, ?1, ?2)",
                    (id, raw),
                )?;
            }
            sip::set_contact_e2e(c, 1, true)
        })
        .unwrap();
        (v, password)
    }

    /// Eingehender Anruf vom Klingeln bis zum Mikrofon: wendet die Vorgabe an
    /// wie [`apply_rule`].
    struct Incoming {
        e2e: telefon::e2e::Secure,
        rule: Option<Rule>,
    }

    impl Incoming {
        fn new() -> Incoming {
            let mut e2e = telefon::e2e::Secure::new();
            e2e.rule(Rule::Unknown);
            Incoming { e2e, rule: None }
        }

        fn check(&mut self, v: &Arc<tresor::Vault>, number: &str) -> Rule {
            let new = rule_for(VaultDb::new(Arc::clone(v)).as_ref(), number);
            if supersedes(self.rule, new) {
                self.e2e.rule(new);
                self.rule = Some(new);
            }
            new
        }

        /// Geht Ton vom Mikrofon lesbar hinaus?
        fn clear(&mut self) -> bool {
            let codec = telefon::codec::Codec::Pcma;
            let voice = codec.encode(&[8_000; telefon::codec::FRAME]);
            (0..60).any(|_| self.e2e.send(codec, &voice, true) == telefon::e2e::Outgoing::Clear)
        }
    }

    /// Gesperrt angenommen, später entsperrt, mit echtem Tresor: Vor der
    /// Prüfung geht nie lesbarer Ton hinaus, danach nur ohne Pflicht.
    #[test]
    fn gesperrt_angenommen_dann_entsperrt() {
        let tmp = tempfile::tempdir().unwrap();
        let (v, password) = vault(tmp.path());
        for (number, rule) in [("+4930123456", Rule::Required), ("030777", Rule::Open)] {
            v.lock();
            let mut call = Incoming::new();
            assert_eq!(call.check(&v, number), Rule::Unknown);
            assert!(!call.clear(), "Mikrofon vor der Prüfung");
            v.unlock(&password).unwrap();
            assert_eq!(call.check(&v, number), rule);
            assert_eq!(call.clear(), rule == Rule::Open, "{number}");
        }
        // Gesperrt bewusst ohne gesprochen: Die Pflicht gilt nach dem
        // Entsperren trotzdem.
        v.lock();
        let mut call = Incoming::new();
        call.check(&v, "030123456");
        call.e2e.release();
        assert!(call.clear());
        v.unlock(&password).unwrap();
        call.check(&v, "030123456");
        assert!(!call.clear(), "Pflicht übergangen");
    }

    /// Scheitert die Abfrage der Kontakte, bleibt das Mikrofon aus, bis sie
    /// wieder geht.
    #[test]
    fn fehler_bei_der_kontaktabfrage() {
        let tmp = tempfile::tempdir().unwrap();
        let (v, _) = vault(tmp.path());
        let rename = |from: &str, to: &str| {
            let d = VaultDb::new(Arc::clone(&v)).unwrap();
            let sql = format!("ALTER TABLE {from} RENAME TO {to}");
            d.run(|c| Ok(c.execute_batch(&sql)?)).unwrap();
        };
        let mut call = Incoming::new();
        rename("dav_items", "weg");
        assert_eq!(call.check(&v, "030777"), Rule::Unknown);
        assert!(!call.clear());
        // Ausgehend gilt dann die Pflicht.
        assert!(wants_e2e(&VaultDb::new(Arc::clone(&v)).unwrap(), "030777"));
        rename("weg", "dav_items");
        assert_eq!(call.check(&v, "030777"), Rule::Open);
        assert!(call.clear());
    }

    /// Angaben in `telefon.json` heben die Prüfung nicht auf, weder fehlend
    /// noch gefälscht oder kaputt.
    #[test]
    fn datei_hebt_pruefung_nicht_auf() {
        let tmp = tempfile::tempdir().unwrap();
        let (v, _) = vault(tmp.path());
        v.lock();
        for text in ["", "kaputt", "{}", r#"{"e2eContacts":false}"#] {
            std::fs::write(tmp.path().join(FILE), text).unwrap();
            let i = Inner {
                local: Local::load(tmp.path()),
                ..ringing()
            };
            assert!(view(&i, None).call.unwrap().unchecked);
            let mut call = Incoming::new();
            assert_eq!(call.check(&v, "030777"), Rule::Unknown);
            assert!(!call.clear(), "{text}");
        }
    }

    /// Gesperrt angenommen, dann entsperrt: Die Pflicht gilt voll und bleibt.
    #[test]
    fn vorgabe_wird_nicht_abgeschwaecht() {
        use Rule::{Open, Required, Unknown};
        for (old, new, want) in [
            (None, Unknown, true),
            (Some(Unknown), Required, true),
            (Some(Unknown), Open, true),
            (Some(Open), Required, true),
            // Die Entscheidung des Nutzers bleibt.
            (Some(Unknown), Unknown, false),
            (Some(Open), Unknown, false),
            (Some(Required), Open, false),
            (Some(Required), Unknown, false),
        ] {
            assert_eq!(supersedes(old, new), want, "{old:?} {new:?}");
        }
    }

    /// Gescannt, gespeichert und im Anruf erkannt; Falsches wird abgewiesen.
    #[test]
    fn schluessel_speichern_und_anwenden() {
        let tmp = tempfile::tempdir().unwrap();
        let (v, _) = vault(tmp.path());
        let d = VaultDb::new(Arc::clone(&v)).unwrap();
        let own = own_identity(&d).unwrap().key();
        assert_eq!(own_identity(&d).unwrap().key(), own, "bei jedem Lesen neu");
        assert!(known_keys(&d, "030123456").unwrap().is_empty());

        let peer = Identity::generate().key();
        let text = identity::to_text(&peer).unwrap();
        let own_text = identity::to_text(&own).unwrap();
        for bad in [own_text.as_str(), "", "https://example.org", &text[..40]] {
            assert!(add_key(&d, 1, bad, 1).is_err(), "{bad:?}");
        }
        assert_eq!(add_key(&d, 1, &format!("{text}\n"), 1).unwrap().len(), 1);
        assert_eq!(known_keys(&d, "030123456"), Some(vec![peer]));
        assert_eq!(known_keys(&d, "030777"), Some(vec![]));

        // Beschädigt oder gesperrt: nicht als „keiner gespeichert“ behandeln.
        d.run(|c| sip::add_contact_key(c, 1, "kaputt", 1)).unwrap();
        assert_eq!(known_keys(&d, "030123456"), None);
        v.lock();
        assert_eq!(known_keys(&d, "030123456"), None);
        assert!(own_identity(&d).is_err());
    }

    /// Ein beschädigter eigener Schlüssel wird gemeldet, nicht ersetzt.
    #[test]
    fn eigener_schluessel_beschaedigt() {
        let tmp = tempfile::tempdir().unwrap();
        let (v, _) = vault(tmp.path());
        let d = VaultDb::new(Arc::clone(&v)).unwrap();
        d.run(|c| sip::identity(c, || Zeroizing::new("kaputt".into())))
            .unwrap();
        assert!(own_identity(&d).is_err());
        assert!(own_identity(&d).is_err());
    }

    #[test]
    fn kamera_nur_beim_scannen() {
        use PermissionKind as K;
        use PermissionResponse::{Allow, Default, Deny};
        assert_eq!(decide(K::Camera, true), Allow);
        assert_eq!(decide(K::Camera, false), Deny);
        for scan in [true, false] {
            assert_eq!(decide(K::Microphone, scan), Deny);
            assert_eq!(decide(K::DisplayCapture, scan), Deny);
            assert_eq!(decide(K::Notifications, scan), Default);
        }
    }

    /// Bis zur Prüfung zeigt die Oberfläche, dass nichts feststeht; die
    /// Vorgabe eines anderen Anrufs zählt nicht.
    #[test]
    fn ungeprueft_sichtbar() {
        let unchecked = |rule| {
            let mut i = ringing();
            i.rule = rule;
            view(&i, None).call.unwrap().unchecked
        };
        assert!(unchecked(None));
        assert!(unchecked(Some((7, None, Rule::Unknown))));
        assert!(unchecked(Some((8, None, Rule::Open))));
        assert!(!unchecked(Some((7, None, Rule::Open))));
        assert!(!unchecked(Some((7, Some(3), Rule::Required))));
    }

    /// Gesperrt ist zu sehen, dass es einen Zugang gibt und ob er verbunden
    /// ist, aber nicht welcher.
    #[test]
    fn gesperrt_nur_zustand() {
        let account: SipAccount = serde_json::from_str(
            r#"{"server":"sip.example.org","port":5060,"username":"alice200"}"#,
        )
        .unwrap();
        let mut i = Inner {
            known: true,
            ..Default::default()
        };
        i.local.account = Some(account);
        let v = view(&i, None);
        assert!(v.account && !v.configured);
        let s = serde_json::to_string(&v).unwrap();
        assert!(
            !s.contains("sip.example.org") && !s.contains("alice200"),
            "{s}"
        );
        assert!(!view(&Inner::default(), None).account);
    }

    /// Ausgeschaltet: kein Status auf dem Sperrbildschirm, auch mit Zugang.
    #[test]
    fn ausgeschaltet_ohne_status() {
        let mut i = ringing();
        i.known = true;
        assert!(view(&i, None).enabled && view(&i, None).account);
        i.local.enabled = false;
        let v = view(&i, None);
        assert!(!v.enabled && !v.account);
    }

    #[test]
    fn meldungstexte() {
        assert_eq!(who("030", Some("Erika")), "Erika (030)");
        assert_eq!(who("030", None), "030");
        assert_eq!(who("", None), "Unbekannte Nummer");
    }

    #[test]
    fn datei_wird_geprueft() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(FILE);
        assert_eq!(Local::load(dir.path()), Local::default());
        let write = |s: &str| std::fs::write(&p, s).unwrap();
        write(
            r#"{"locked":true,"account":{"server":"sip.example.org","port":5060,"username":"200"}}"#,
        );
        assert_eq!(
            Local::load(dir.path()).account.unwrap().server,
            "sip.example.org"
        );
        write(
            r#"{"locked":true,"account":{"server":"sip.example.org\r\nx","port":5060,"username":"200"}}"#,
        );
        assert!(Local::load(dir.path()).account.is_none());
        // Dateien von vor dem Schalter: eingeschaltet.
        write(r#"{"locked":false}"#);
        let l = Local::load(dir.path());
        assert!(l.enabled && !l.locked);
        write(r#"{"enabled":false}"#);
        assert!(!Local::load(dir.path()).enabled);
        write("kaputt");
        assert_eq!(Local::load(dir.path()), Local::default());
    }
}
