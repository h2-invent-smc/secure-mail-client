//! `mailto:`- und `tel:`-Links aus anderen Programmen.
//!
//! - Die Schemata `mailto` und `tel` meldet `tauri-plugin-deep-link` beim System an
//!   (`tauri.conf.json`). Läuft die App schon, leitet
//!   `tauri-plugin-single-instance` den Link an sie weiter.
//! - Der Link wird im Kern geprüft (`mailkern::mailto`, `mailkern::tel`) und
//!   nur im Arbeitsspeicher vorgemerkt. Die Oberfläche holt ihn mit
//!   `mailto_take` bzw. `tel_take` ab, aber nur entsperrt; gesperrt wartet er
//!   bis zum Entsperren.
//! - Gesendet oder gewählt wird nie automatisch: Jede Webseite kann solche
//!   Links öffnen. Sie füllen nur ein Schreibfenster bzw. das Nummernfeld.

use std::sync::{Arc, Mutex};

use mailkern::mailto::{self, MailtoDraft};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::{AppState, CmdResult};

/// Ereignis an die Oberfläche: ein Link wartet (ohne Inhalt).
pub const EVENT: &str = "mailto";
pub const EVENT_TEL: &str = "tel";

/// Zuletzt geöffneter Link (nur Arbeitsspeicher).
pub struct Pending<T>(Mutex<Option<T>>);

impl<T> Default for Pending<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

/// Geprüfte Rufnummer eines `tel`-Links.
pub struct Number(String);

impl<T> Pending<T> {
    fn put(&self, d: T) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(d);
    }
    fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Wählt aus übergebenen Adressen den letzten gültigen `mailto`-Link.
fn pick<'a>(urls: impl IntoIterator<Item = &'a str>) -> Option<MailtoDraft> {
    urls.into_iter()
        .filter(|u| {
            u.get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("mailto:"))
        })
        .filter_map(|u| mailto::parse(u).ok())
        .last()
}

/// Letzte gültige Rufnummer aus übergebenen `tel`-Links.
fn pick_number<'a>(urls: impl IntoIterator<Item = &'a str>) -> Option<Number> {
    urls.into_iter()
        .filter_map(mailkern::tel::parse)
        .last()
        .map(Number)
}

/// Fenster einblenden und nach vorn holen (auch aus dem Tray).
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn accept<R: Runtime>(app: &AppHandle<R>, urls: &[String]) {
    if let Some(d) = pick(urls.iter().map(String::as_str)) {
        app.state::<Pending<MailtoDraft>>().put(d);
        show_main(app);
        let _ = app.emit(EVENT, ());
    }
    if let Some(n) = pick_number(urls.iter().map(String::as_str)) {
        app.state::<Pending<Number>>().put(n);
        show_main(app);
        let _ = app.emit(EVENT_TEL, ());
    }
}

/// Im Setup aufrufen: Links beim Start und während des Laufs annehmen.
pub fn init(app: &AppHandle) {
    use tauri_plugin_deep_link::DeepLinkExt;
    app.manage(Pending::<MailtoDraft>::default());
    app.manage(Pending::<Number>::default());
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        let urls: Vec<String> = event.urls().iter().map(|u| u.as_str().to_owned()).collect();
        accept(&handle, &urls);
    });
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        let urls: Vec<String> = urls.iter().map(|u| u.as_str().to_owned()).collect();
        accept(app, &urls);
    }
}

/// Wartenden Link abholen (nur entsperrt; gesperrt bleibt er vorgemerkt).
#[tauri::command]
pub fn mailto_take(
    state: State<'_, Arc<AppState>>,
    pending: State<'_, Pending<MailtoDraft>>,
) -> Option<MailtoDraft> {
    let unlocked = state.vault().is_some_and(|v| v.is_unlocked());
    if unlocked { pending.take() } else { None }
}

/// Wartende Rufnummer abholen (nur entsperrt; gesperrt bleibt sie vorgemerkt).
#[tauri::command]
pub fn tel_take(
    state: State<'_, Arc<AppState>>,
    pending: State<'_, Pending<Number>>,
) -> Option<String> {
    let unlocked = state.vault().is_some_and(|v| v.is_unlocked());
    if unlocked {
        pending.take().map(|n| n.0)
    } else {
        None
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultInfo {
    /// `macos`, `windows`, `linux`.
    platform: &'static str,
    /// Linux/Windows: als Programm für das Schema registriert (macOS: unbekannt).
    registered: Option<bool>,
    /// Knopf „Als Standard festlegen“ möglich (nicht unter macOS).
    can_register: bool,
}

#[tauri::command]
pub fn mailto_status(app: AppHandle) -> DefaultInfo {
    status(&app, "mailto")
}

#[tauri::command]
pub fn tel_status(app: AppHandle) -> DefaultInfo {
    status(&app, "tel")
}

fn status(app: &AppHandle, scheme: &str) -> DefaultInfo {
    use tauri_plugin_deep_link::DeepLinkExt;
    let platform = std::env::consts::OS;
    let macos = platform == "macos";
    DefaultInfo {
        platform: match platform {
            "macos" => "macos",
            "windows" => "windows",
            _ => "linux",
        },
        registered: if macos {
            None
        } else {
            app.deep_link().is_registered(scheme).ok()
        },
        can_register: !macos,
    }
}

#[tauri::command]
pub fn mailto_register_default(app: AppHandle) -> CmdResult<()> {
    if cfg!(target_os = "macos") {
        return Err("Unter macOS bitte in Mail → Einstellungen → Allgemein das Standard-E-Mail-Programm wählen.".into());
    }
    register(
        &app,
        "mailto",
        "Die App ließ sich nicht als Mailprogramm anmelden.",
    )
}

#[tauri::command]
pub fn tel_register_default(app: AppHandle) -> CmdResult<()> {
    if cfg!(target_os = "macos") {
        return Err("Unter macOS bitte in Telefon oder FaceTime → Einstellungen → Allgemein das Programm für Anrufe wählen.".into());
    }
    register(
        &app,
        "tel",
        "Die App ließ sich nicht als Telefonprogramm anmelden.",
    )
}

/// Linux: per `xdg-mime` als Standard für das Schema setzen. Windows: als
/// Programm dafür anmelden und die Standard-Apps öffnen (dort wählt der
/// Nutzer). macOS: nicht per API (bräuchte FFI); Anleitung in der Oberfläche.
fn register(app: &AppHandle, scheme: &str, error: &str) -> CmdResult<()> {
    use tauri_plugin_deep_link::DeepLinkExt;
    app.deep_link()
        .register(scheme)
        .map_err(|_| error.to_owned())?;
    #[cfg(windows)]
    {
        use tauri_plugin_opener::OpenerExt;
        let _ = app
            .opener()
            .open_url("ms-settings:defaultapps", None::<&str>);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_mailto_der_letzte_gilt() {
        assert_eq!(pick(["--hidden", "https://example.org"]), None);
        let d = pick([
            "/pfad/zur/app",
            "mailto:a@example.org",
            "MAILTO:b@example.org?subject=x",
        ])
        .unwrap();
        assert_eq!((d.to.as_str(), d.subject.as_str()), ("b@example.org", "x"));
        // Ungültiger Link wird übergangen.
        let long = format!("mailto:x@example.org?body={}", "y".repeat(mailto::MAX_URL));
        let d = pick(["mailto:a@example.org", long.as_str()]).unwrap();
        assert_eq!(d.to, "a@example.org");
    }

    /// Beide Schemata bleiben getrennt; Steuercodes werden verworfen.
    #[test]
    fn nur_gueltige_rufnummern() {
        let n = |u: &[&str]| pick_number(u.iter().copied()).map(|n| n.0);
        assert_eq!(n(&["--hidden", "mailto:a@example.org"]), None);
        assert_eq!(n(&["tel:**21*0900123456%23"]), None);
        assert_eq!(
            n(&["TEL:+49-30-123456", "tel:*21#"]).as_deref(),
            Some("+4930123456")
        );
        assert_eq!(pick(["tel:030123456"]), None);
    }

    #[test]
    fn abholen_leert() {
        let p = Pending::default();
        assert_eq!(p.take(), None);
        p.put(mailto::parse("mailto:a@example.org").unwrap());
        assert_eq!(p.take().unwrap().to, "a@example.org");
        assert_eq!(p.take(), None);
    }
}
