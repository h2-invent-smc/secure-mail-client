//! Meetling: Anmeldung und Konferenzen für Termine.
//!
//! - Anmeldung: Das Token gibt der Server nur an eine angemeldete
//!   Browser-Sitzung heraus. Dafür öffnet die App ein eigenes Fenster
//!   (privater Modus, keine Cookies auf der Platte) mit dem Anmeldeweg der
//!   Installation, auch über SSO und MFA. Das Fenster hat keine
//!   Tauri-Rechte (Capabilities gelten nur für `main`), lädt nur HTTPS,
//!   keine Downloads und keine weiteren Fenster.
//! - Übernommen wird nur der Inhalt des exakten Anmelde-Endpunkts, geprüft
//!   im Kern (`mailkern::meetling`).
//! - Ersatzweg: im Systembrowser anmelden und die Antwort einfügen.
//! - Relay: Das Fenster läuft über einen eigenen lokalen Proxy durch den
//!   Tunnel. Unter macOS geht das nicht (Proxy je Fenster erst ab macOS 14);
//!   dort bleibt mit Relay nur der Ersatzweg, nie eine Direktverbindung.
//! - Das Token liegt im Schlüsselbund, Adresse und Name im Tresor. Eine
//!   Sperre schließt das Fenster und verwirft die laufende Anmeldung.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mailkern::Error;
use mailkern::autoconfig;
use mailkern::credentials::CredentialKey;
use mailkern::meetling::{self, Account, Client, Conference, Login, Server};
use mailkern::relay::{self, BrowserProxy, Mode, Url};
use mailkern::store::{Db, VaultDb};
use serde::Serialize;
use tauri::webview::{NewWindowResponse, PageLoadEvent, PermissionResponse, WebviewWindowBuilder};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindow, WindowEvent};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::{AppState, CmdResult};

/// Fenster der Anmeldung; steht bewusst in keiner Capability.
const LABEL: &str = "meetling-anmeldung";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Prüftakt, ob der Weg des Fensters noch zur Relay-Einstellung passt.
const ROUTE_TICK: Duration = Duration::from_millis(500);
/// Höchstlänge einer eingefügten bzw. gelesenen Anmeldeantwort.
const MAX_LOGIN_TEXT: usize = 4096;

/// Liest Adresse und Text des angezeigten Dokuments. JSON zeigen die
/// Browser in einem `<pre>`; eigene Bedienelemente stehen daneben.
const READ_SCRIPT: &str = r#"(() => { try {
  const e = document.querySelector("pre") || document.body;
  return [location.href, String(e ? e.textContent : "").slice(0, 4097)];
} catch (_) { return null; } })()"#;

fn kern(e: Error) -> String {
    e.to_string()
}

fn db(state: &AppState) -> CmdResult<VaultDb> {
    state
        .vault()
        .and_then(VaultDb::new)
        .ok_or_else(|| tresor::Error::Locked.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetlingStatus {
    /// Angemeldete Installation; `None`: nicht angemeldet.
    url: Option<String>,
    name: Option<String>,
    /// Vom Relay vorgegebene Installation (Konfiguration ab
    /// `smc-config.v5`): Die Adresse lässt sich nicht ändern.
    fixed_url: Option<String>,
    /// Das Anmeldefenster ist nutzbar (nicht unter macOS mit Relay).
    window: bool,
}

fn window_supported(mode: &Mode) -> bool {
    !cfg!(target_os = "macos") || matches!(mode, Mode::Direct)
}

/// Adresse für eine Anmeldung; eine Vorgabe vom Relay setzt der Kern durch.
fn login_base(state: &AppState, url: &str) -> CmdResult<Url> {
    db(state)?
        .run(|c| autoconfig::meetling_base(c, url))
        .map_err(kern)
}

fn status(state: &AppState) -> CmdResult<MeetlingStatus> {
    let (acc, fixed) = db(state)?
        .run(|c| {
            Ok((
                autoconfig::meetling_account(c)?,
                autoconfig::managed_meetling(c)?,
            ))
        })
        .map_err(kern)?;
    let (url, name) = acc.map(|a| (a.url, a.name)).unzip();
    Ok(MeetlingStatus {
        url,
        name,
        fixed_url: fixed.map(|u| u.to_string()),
        window: window_supported(&relay::mode()),
    })
}

#[tauri::command]
pub fn meetling_get(state: State<'_, Arc<AppState>>) -> CmdResult<MeetlingStatus> {
    status(&state)
}

// --------------------------------------------------------------- Anmeldung

enum Event {
    Done(Login),
    Failed(Error),
    Closed,
}

/// Schließt das Fenster in jedem Fall (Erfolg, Fehler, Sperre, Abbruch).
struct OpenWindow(WebviewWindow);

impl Drop for OpenWindow {
    fn drop(&mut self) {
        let _ = self.0.destroy();
    }
}

/// Wertet das Ergebnis von [`READ_SCRIPT`] aus. `None`: noch keine Antwort
/// der Anmeldung (z. B. eine Webseite), das Fenster bleibt offen.
fn read_result(base: &Url, json: &str) -> Option<Event> {
    let (href, text): (String, Zeroizing<String>) = serde_json::from_str(json)
        .ok()
        .map(|(h, t): (String, String)| (h, Zeroizing::new(t)))?;
    let href = Url::parse(&href).ok()?;
    if !meetling::is_login_url(base, &href) || text.len() > MAX_LOGIN_TEXT {
        return None;
    }
    match meetling::parse_login(&text) {
        Ok(l) => Some(Event::Done(l)),
        Err(Error::MeetlingAuth) => Some(Event::Failed(Error::Meetling(
            "Der Server hat keine Anmeldung angeboten. Bitte die Adresse prüfen",
        ))),
        Err(_) => None,
    }
}

/// Navigiert außerhalb des laufenden Ereignisses.
fn navigate_later(app: &AppHandle, url: Url) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.navigate(url);
        }
    });
}

fn open_window(
    app: &AppHandle,
    base: &Url,
    proxy: Option<&BrowserProxy>,
    tx: mpsc::Sender<Event>,
) -> mailkern::Result<OpenWindow> {
    let failed = || Error::Meetling("Das Anmeldefenster lässt sich nicht öffnen");
    let login = meetling::login_url(base)?;
    // Höchstens eine Rückleitung über HTTP wird abgefangen (keine Schleife).
    let recovered = AtomicBool::new(false);
    let (nav_app, nav_base) = (app.clone(), base.clone());
    let new_app = app.clone();
    let (load_base, load_tx) = (base.clone(), tx.clone());
    let mut b = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(login.clone()))
        .title("Meetling – Anmelden")
        .inner_size(900.0, 720.0)
        .center()
        .incognito(true)
        .devtools(false)
        .disable_drag_drop_handler()
        .on_navigation(move |u| {
            if meetling::may_navigate(u) {
                return true;
            }
            if meetling::returns_via_http(&nav_base, u)
                && !recovered.swap(true, Ordering::SeqCst)
                && let Ok(l) = meetling::login_url(&nav_base)
            {
                navigate_later(&nav_app, l);
            }
            false
        })
        // SSO in einem weiteren Fenster: im selben Fenster fortsetzen.
        .on_new_window(move |u, _| {
            if u.scheme() == "https" && meetling::may_navigate(&u) {
                navigate_later(&new_app, u);
            }
            NewWindowResponse::Deny
        })
        // Eine Antwort mit Token darf nie als Datei auf der Platte landen.
        .on_download(|_, _| false)
        .on_permission_request(|_, _| PermissionResponse::Deny)
        .on_page_load(move |w, p| {
            // Kein Adressfeld: Der Titel zeigt, wem man sein Passwort gibt.
            if let Some(h) = p.url().host_str() {
                let _ = w.set_title(&format!("Meetling – Anmelden ({h})"));
            }
            if p.event() != PageLoadEvent::Finished || !meetling::is_login_url(&load_base, p.url())
            {
                return;
            }
            let (base, tx) = (load_base.clone(), load_tx.clone());
            let _ = w.eval_with_callback(READ_SCRIPT, move |json| {
                if let Some(e) = read_result(&base, &json) {
                    let _ = tx.try_send(e);
                }
            });
        });
    if cfg!(windows) {
        // WebView2 verlangt je Datenordner gleiche Startargumente (Proxy).
        let dir = crate::appdirs::local_data(app)
            .map_err(|_| failed())?
            .join(LABEL);
        let _ = std::fs::remove_dir_all(&dir);
        b = b.data_directory(dir);
    }
    if let Some(p) = proxy {
        let addr = format!("http://127.0.0.1:{}", p.port());
        b = b.proxy_url(Url::parse(&addr).map_err(|_| failed())?);
        if cfg!(windows) {
            // Ersetzt die Vorgaben von wry (samt Proxy), daher vollständig;
            // zusätzlich kein WebRTC am Proxy vorbei.
            b = b.additional_browser_args(&format!(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --proxy-server={addr} --proxy-bypass-list=<-loopback> --force-webrtc-ip-handling-policy=disable_non_proxied_udp"
            ));
        }
    }
    let w = b.build().map_err(|_| failed())?;
    w.on_window_event(move |e| {
        if matches!(e, WindowEvent::Destroyed) {
            let _ = tx.try_send(Event::Closed);
        }
    });
    Ok(OpenWindow(w))
}

/// Öffnet das Fenster und wartet auf das Ergebnis. `None`: abgebrochen.
async fn sign_in(app: &AppHandle, base: &Url) -> mailkern::Result<Option<Login>> {
    if !window_supported(&relay::mode()) {
        return Err(Error::Meetling(
            "Mit eingeschaltetem Relay ist das Anmeldefenster unter macOS nicht verfügbar. Bitte im Browser anmelden",
        ));
    }
    // Reihenfolge: Der Proxy muss das Fenster überdauern.
    let proxy = relay::browser_proxy(base.port_or_known_default().unwrap_or(443))?;
    let (tx, mut rx) = mpsc::channel(4);
    let _window = open_window(app, base, proxy.as_ref(), tx)?;
    let deadline = tokio::time::Instant::now() + LOGIN_TIMEOUT;
    loop {
        tokio::select! {
            e = rx.recv() => return match e {
                Some(Event::Done(l)) => Ok(Some(l)),
                Some(Event::Failed(e)) => Err(e),
                Some(Event::Closed) | None => Ok(None),
            },
            _ = tokio::time::sleep_until(deadline) => {
                return Err(Error::Meetling("Die Anmeldung wurde nach fünf Minuten beendet"));
            }
            _ = tokio::time::sleep(ROUTE_TICK) => {
                if !relay::browser_route_current(proxy.as_ref()) {
                    return Err(Error::Meetling(
                        "Die Relay-Einstellung hat sich geändert. Bitte erneut anmelden",
                    ));
                }
            }
        }
    }
}

/// Speichert die Anmeldung: Token im Schlüsselbund (ohne Schlüsselbund bis
/// zur Sperre im Arbeitsspeicher), Adresse und Name im Tresor.
async fn save(state: &Arc<AppState>, base: Url, login: Login) -> CmdResult<MeetlingStatus> {
    let st = Arc::clone(state);
    crate::blocking(move || {
        let d = db(&st)?;
        // Vorgabe erneut prüfen: Sie kann während der Anmeldung gekommen sein.
        login_base(&st, base.as_str())?;
        let old = d.run(|c| meetling::account(c)).map_err(kern)?;
        let key = CredentialKey::meetling(&base);
        st.creds.store(&key, &login.token).map_err(kern)?;
        let acc = Account {
            url: base.to_string(),
            name: login.name,
        };
        if let Err(e) = d.run(|c| meetling::set_account(c, Some(&acc))) {
            let _ = st.creds.remove(&key);
            return Err(kern(e));
        }
        if let Some(old) = old.and_then(|a| a.base().ok()).filter(|b| *b != base) {
            let _ = st.creds.remove(&CredentialKey::meetling(&old));
        }
        status(&st)
    })
    .await
}

/// Meldet über das Anmeldefenster an. Abgebrochen: Status unverändert.
#[tauri::command]
pub async fn meetling_login(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    url: String,
) -> CmdResult<MeetlingStatus> {
    let base = login_base(&state, &url)?;
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_focus();
        return Err("Eine Anmeldung bei Meetling läuft bereits.".into());
    }
    match crate::cancellable(&state, sign_in(&app, &base)).await? {
        Some(l) => save(&state, base, l).await,
        None => status(&state),
    }
}

/// Lädt im offenen Fenster erneut den Anmelde-Endpunkt (falls das SSO nach
/// der Anmeldung nicht von selbst zurückführt) bzw. schließt es.
#[tauri::command]
pub fn meetling_login_return(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    url: String,
) -> CmdResult<()> {
    let base = login_base(&state, &url)?;
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.navigate(meetling::login_url(&base).map_err(kern)?);
        let _ = w.set_focus();
    }
    Ok(())
}

#[tauri::command]
pub fn meetling_login_cancel(app: AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.destroy();
    }
}

/// Ersatzweg: Anmelde-Endpunkt im Systembrowser öffnen (wie jeder Link
/// außerhalb des Relays).
#[tauri::command]
pub fn meetling_login_browser(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    url: String,
) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let base = login_base(&state, &url)?;
    app.opener()
        .open_url(
            meetling::login_url(&base).map_err(kern)?.as_str(),
            None::<&str>,
        )
        .map_err(|_| "Der Browser konnte nicht geöffnet werden.".to_owned())
}

/// Ersatzweg: eingefügte Antwort des Anmelde-Endpunkts übernehmen.
#[tauri::command]
pub async fn meetling_login_paste(
    state: State<'_, Arc<AppState>>,
    url: String,
    response: String,
) -> CmdResult<MeetlingStatus> {
    let response = Zeroizing::new(response);
    let base = login_base(&state, &url)?;
    if response.len() > MAX_LOGIN_TEXT {
        return Err("Die eingefügte Antwort ist zu lang.".into());
    }
    let login = meetling::parse_login(&response).map_err(|e| match e {
        Error::MeetlingAuth => "Im Browser bist du noch nicht bei Meetling angemeldet.".to_owned(),
        _ => "Das ist nicht die Antwort der Meetling-Anmeldung. Bitte den ganzen Text der Seite kopieren.".to_owned(),
    })?;
    save(&state, base, login).await
}

// --------------------------------------------------------------- Abmeldung

/// Entfernt Token, Adresse und Namen von diesem Gerät.
pub(crate) fn forget(state: &AppState) -> CmdResult<()> {
    let d = db(state)?;
    if let Some(b) = d
        .run(|c| meetling::account(c))
        .map_err(kern)?
        .and_then(|a| a.base().ok())
    {
        state
            .creds
            .remove(&CredentialKey::meetling(&b))
            .map_err(kern)?;
    }
    d.run(|c| meetling::set_account(c, None)).map_err(kern)
}

/// Übernimmt die Vorgabe vom Relay: Eine Anmeldung bei einer anderen
/// Installation wird auf diesem Gerät entfernt.
pub(crate) fn enforce(state: &AppState, fixed: &Url) -> CmdResult<()> {
    let acc = db(state)?.run(|c| meetling::account(c)).map_err(kern)?;
    if acc.is_some_and(|a| a.base().is_ok_and(|b| b != *fixed)) {
        forget(state)?;
    }
    Ok(())
}

async fn forget_later(state: &Arc<AppState>) -> CmdResult<()> {
    let st = Arc::clone(state);
    crate::blocking(move || forget(&st)).await
}

/// API-Zugang mit dem gespeicherten Token.
async fn client(state: &Arc<AppState>) -> CmdResult<Client> {
    let st = Arc::clone(state);
    crate::blocking(move || {
        let base = db(&st)?
            .run(|c| autoconfig::meetling_account(c))
            .map_err(kern)?
            .ok_or_else(|| kern(Error::MeetlingAuth))?
            .base()
            .map_err(kern)?;
        let token = st
            .creds
            .load(&CredentialKey::meetling(&base))
            .map_err(kern)?
            .ok_or_else(|| kern(Error::MeetlingAuth))?;
        Client::new(&st.trust, base, token).map_err(kern)
    })
    .await
}

/// Meldet ab. `everywhere`: Token zuerst auf dem Server widerrufen (gilt je
/// Nutzer, also auch für das Outlook-Add-in); scheitert das, bleibt die
/// Anmeldung bestehen. Sonst nur auf diesem Gerät entfernen.
#[tauri::command]
pub async fn meetling_logout(
    state: State<'_, Arc<AppState>>,
    everywhere: bool,
) -> CmdResult<MeetlingStatus> {
    if everywhere {
        let c = client(&state).await?;
        crate::cancellable(&state, c.logout()).await?;
    }
    forget_later(&state).await?;
    status(&state)
}

// -------------------------------------------------------------- Konferenzen

/// Führt einen API-Aufruf aus. Gilt das Token nicht mehr, wird die
/// Anmeldung auf diesem Gerät entfernt.
async fn call<T>(
    state: &Arc<AppState>,
    fut: impl Future<Output = mailkern::Result<T>>,
) -> CmdResult<T> {
    let mut expired = false;
    let r = crate::cancellable(state, async {
        fut.await
            .inspect_err(|e| expired = matches!(e, Error::MeetlingAuth))
    })
    .await;
    if expired {
        let _ = forget_later(state).await;
    }
    r
}

#[tauri::command]
pub async fn meetling_servers(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<Server>> {
    let c = client(&state).await?;
    call(&state, c.servers()).await
}

/// Legt eine Konferenz an; an den Server geht nur die Server-ID.
#[tauri::command]
pub async fn meetling_create(
    state: State<'_, Arc<AppState>>,
    server_id: String,
) -> CmdResult<Conference> {
    let c = client(&state).await?;
    call(&state, c.create(&server_id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZIEL: &str = "https://meet.example.org/room/outlook/plugin/outlooklogin";

    fn lesen(href: &str, text: &str) -> Option<Event> {
        let base = meetling::parse_base("meet.example.org").unwrap();
        read_result(&base, &serde_json::to_string(&(href, text)).unwrap())
    }

    #[test]
    fn token_nur_vom_anmelde_endpunkt() {
        let gut = r#"{"token":"abc","name":"Erika"}"#;
        assert!(matches!(lesen(ZIEL, gut), Some(Event::Done(l)) if l.name == "Erika"));
        for fremd in [
            "https://boese.example.com/room/outlook/plugin/outlooklogin",
            "https://meet.example.org/andere",
            "https://meet.example.org/room/outlook/plugin/outlooklogin?x=1",
            "http://meet.example.org/room/outlook/plugin/outlooklogin",
            "",
        ] {
            assert!(lesen(fremd, gut).is_none(), "{fremd}");
        }
        // Webseite am Endpunkt: weiter warten, nicht abbrechen.
        assert!(lesen(ZIEL, "Bitte anmelden").is_none());
        assert!(lesen(ZIEL, &" ".repeat(MAX_LOGIN_TEXT + 1)).is_none());
        // Kein angemeldeter Benutzer: verständliche Meldung statt Warten.
        assert!(matches!(
            lesen(ZIEL, r#"{"error":true,"reason":"No user loged in"}"#),
            Some(Event::Failed(_))
        ));
        let base = meetling::parse_base("meet.example.org").unwrap();
        for kaputt in ["null", "", "[]", "{}", "[1,2]"] {
            assert!(read_result(&base, kaputt).is_none(), "{kaputt}");
        }
    }

    /// Das Anmeldefenster zeigt fremde Seiten und darf keine Rechte haben.
    #[test]
    fn anmeldefenster_ohne_capability() {
        let c: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        assert_eq!(c["windows"], serde_json::json!(["main"]));
        assert!(c.get("remote").is_none() && c.get("webviews").is_none());
    }
}
