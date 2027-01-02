//! Sicherung und Wiederherstellung (Konzept Abschn. 7) sowie „Master-Passwort
//! vergessen“.
//!
//! - Das Wiederherstellungsgeheimnis erzeugt der Kern; die Oberfläche zeigt es
//!   genau einmal an. Danach gibt es keinen Befehl, der es erneut liefert.
//! - Speicher- und Öffnen-Dialog öffnet der Kern; die Oberfläche kennt keine
//!   Pfade. Gelesen werden höchstens [`tresor::backup::MAX_BACKUP`] Bytes.
//! - Wiederhergestellte Sendeaufträge bleiben angehalten („Versandstatus
//!   unklar“), bis der Nutzer sie geprüft und ausdrücklich erneut gesendet hat.
//! - Was außerhalb des Tresors liegt (Erscheinungsbild, Mitteilungen,
//!   Update-Suche), sammelt [`app_settings`] ein. Beim
//!   Wiederherstellen gilt es nur, wo hier noch der Standard steht.
//! - Zurücksetzen löscht nur die Tresordateien und die Hinweisdatei für den
//!   gesperrten Zustand, nach ausdrücklicher Bestätigung.

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mailkern::backup::{self, Contents};
use mailkern::store::{Db, VaultDb};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

use crate::{AppState, CmdResult};

/// Wort, das zum Zurücksetzen eingegeben werden muss.
pub(crate) const RESET_WORD: &str = "ZURÜCKSETZEN";
/// Dateiendung der Sicherung.
const EXT: &str = backup::EXTENSION;

fn kern(e: mailkern::Error) -> String {
    e.to_string()
}

fn db(state: &AppState) -> CmdResult<VaultDb> {
    state
        .vault()
        .and_then(VaultDb::new)
        .ok_or_else(|| tresor::Error::Locked.to_string())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn internal<E>(_: E) -> String {
    "Interner Fehler.".to_owned()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupStatus {
    has_secret: bool,
    last_backup: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    /// `false`: Dialog abgebrochen.
    done: bool,
    contents: Option<Contents>,
}

/// Einstellungen außerhalb des Tresors. Jeder Teil für sich: Ein unlesbarer
/// hält die anderen nicht auf.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AppSettings {
    ui: serde_json::Value,
    notify: serde_json::Value,
    updates: serde_json::Value,
}

fn app_settings(dir: &Path) -> Option<serde_json::Value> {
    fn v<T: Serialize>(t: &T) -> serde_json::Value {
        serde_json::to_value(t).unwrap_or_default()
    }
    serde_json::to_value(AppSettings {
        ui: v(&crate::ui::load(dir)),
        notify: v(&crate::notify::load_prefs(dir)),
        updates: v(&crate::update::load_settings(dir)),
    })
    .ok()
}

/// Übernimmt je Feld den gesicherten Wert, wo hier noch der Standard gilt.
/// Ungültige Werte: alles bleibt, wie es ist.
fn merged<T: Serialize + DeserializeOwned + Default>(current: T, saved: &serde_json::Value) -> T {
    let (Ok(mut now), Ok(std)) = (
        serde_json::to_value(&current),
        serde_json::to_value(T::default()),
    ) else {
        return current;
    };
    if let Some(now) = now.as_object_mut() {
        for (key, v) in now.iter_mut() {
            if std.get(key) == Some(v)
                && let Some(s) = saved.get(key)
            {
                *v = s.clone();
            }
        }
    }
    serde_json::from_value(now).unwrap_or(current)
}

/// Erscheinungsbild, Mitteilungen und Update-Suche übernehmen. Gibt zurück,
/// was sich nicht speichern ließ.
fn restore_app(app: &AppHandle, dir: &Path, s: &AppSettings) -> Vec<String> {
    let mut failed = Vec::new();
    let ui = merged(crate::ui::load(dir), &s.ui).sanitized();
    if crate::ui::store(dir, &ui).is_ok() {
        crate::ui::apply_window_theme(app, ui.theme);
    } else {
        failed.push("Erscheinungsbild".to_owned());
    }
    let notify = merged(crate::notify::load_prefs(dir), &s.notify);
    if crate::notify::set_prefs(app, notify).is_err() {
        failed.push("Mitteilungen".to_owned());
    }
    let updates = merged(crate::update::load_settings(dir), &s.updates);
    if crate::update::store_settings(dir, updates).is_err() {
        failed.push("Update-Suche".to_owned());
    }
    failed
}

#[tauri::command]
pub fn backup_status(state: State<'_, Arc<AppState>>) -> CmdResult<BackupStatus> {
    let db = db(&state)?;
    let (has_secret, last_backup) = db
        .run(|c| Ok((backup::has_secret(c)?, backup::last_backup(c)?)))
        .map_err(kern)?;
    Ok(BackupStatus {
        has_secret,
        last_backup,
    })
}

/// Erzeugt ein neues Wiederherstellungsgeheimnis und gibt es einmalig zurück.
#[tauri::command]
pub fn backup_new_secret(state: State<'_, Arc<AppState>>) -> CmdResult<String> {
    let db = db(&state)?;
    let s = db.run(|c| backup::new_secret(c)).map_err(kern)?;
    Ok(s.as_str().to_owned())
}

/// Erstellt eine Sicherung; Speicherort wählt der Nutzer im Systemdialog.
#[tauri::command]
pub async fn backup_create(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> CmdResult<BackupResult> {
    let vault = state
        .vault()
        .ok_or_else(|| tresor::Error::Locked.to_string())?;
    let session = vault.current_session();
    let db = db(&state)?;
    if !db.run(|c| backup::has_secret(c)).map_err(kern)? {
        return Err("Zuerst ein Wiederherstellungsgeheimnis einrichten.".into());
    }
    let name = backup::file_name(now(), &mailkern::dav::ical::system_zone());
    let app2 = app.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app2
            .dialog()
            .file()
            .set_title("Sicherung speichern")
            .set_file_name(name)
            .add_filter("Sicherung", &[EXT]);
        if let Ok(dir) = tauri::Manager::path(&app2).document_dir() {
            d = d.set_directory(dir);
        }
        d.blocking_save_file()
    })
    .await
    .map_err(internal)?;
    let Some(chosen) = chosen else {
        return Ok(BackupResult {
            done: false,
            contents: None,
        });
    };
    let path = chosen
        .into_path()
        .map_err(|_| "Dieser Speicherort wird nicht unterstützt.".to_owned())?;
    if vault.current_session() != session || session.is_none() {
        return Err(kern(mailkern::Error::Cancelled));
    }
    let settings = crate::appdirs::config(&app)
        .ok()
        .and_then(|d| app_settings(&d));
    let t = now();
    let (data, contents) = tauri::async_runtime::spawn_blocking(move || {
        db.run(|c| backup::create(c, t, settings)).map_err(kern)
    })
    .await
    .map_err(internal)??;
    // #179: Nach einer Sperre während des Schreibens bleibt keine Datei.
    let v = vault.clone();
    tauri::async_runtime::spawn_blocking(move || {
        mailkern::export::write_checked(&path, &data, || v.current_session() == session)
    })
    .await
    .map_err(internal)?
    .map_err(kern)?;
    Ok(BackupResult {
        done: true,
        contents: Some(contents),
    })
}

/// Stellt eine Sicherung wieder her; Datei wählt der Nutzer im Systemdialog.
#[tauri::command]
pub async fn backup_restore(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    secret: String,
) -> CmdResult<BackupResult> {
    let secret = Zeroizing::new(secret);
    // Eingabe vor dem Dialog prüfen (Format, nicht Richtigkeit).
    tresor::backup::normalize_secret(&secret).map_err(|e| e.to_string())?;
    let vault = state
        .vault()
        .ok_or_else(|| tresor::Error::Locked.to_string())?;
    let session = vault.current_session();
    let db = db(&state)?;
    let app2 = app.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        app2.dialog()
            .file()
            .set_title("Sicherung öffnen")
            .add_filter("Sicherung", &[EXT])
            .blocking_pick_file()
    })
    .await
    .map_err(internal)?;
    let Some(chosen) = chosen else {
        return Ok(BackupResult {
            done: false,
            contents: None,
        });
    };
    let path = chosen
        .into_path()
        .map_err(|_| "Dieser Speicherort wird nicht unterstützt.".to_owned())?;
    let t = now();
    let app2 = app.clone();
    let contents = tauri::async_runtime::spawn_blocking(move || {
        let meta =
            std::fs::metadata(&path).map_err(|_| "Datei kann nicht gelesen werden.".to_owned())?;
        if !meta.is_file() || meta.len() > (tresor::backup::MAX_BACKUP + 1024) as u64 {
            return Err(kern(mailkern::Error::BackupFormat));
        }
        let data = Zeroizing::new(
            std::fs::read(&path).map_err(|_| "Datei kann nicht gelesen werden.".to_owned())?,
        );
        let opened = backup::open(&secret, &data).map_err(kern)?;
        // Nach Dialog, Lesen und Entschlüsseln: nur übernehmen, wenn dieselbe Sitzung
        // noch entsperrt ist.
        if vault.current_session() != session || session.is_none() {
            return Err(kern(mailkern::Error::Cancelled));
        }
        let dir = crate::appdirs::config(&app2)
            .map_err(|_| "Konfigurationsordner nicht verfügbar.".to_owned())?;
        let settings: AppSettings = opened
            .app()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let mut contents = db.run(|c| opened.restore(c, t)).map_err(kern)?;
        contents
            .not_restored
            .extend(restore_app(&app2, &dir, &settings));
        Ok(contents)
    })
    .await
    .map_err(internal)??;
    crate::notify::refresh(&app);
    Ok(BackupResult {
        done: true,
        contents: Some(contents),
    })
}

/// „Master-Passwort vergessen“: Tresor endgültig löschen, zurück zur
/// Einrichtung. Nur mit dem Bestätigungswort.
#[tauri::command]
pub async fn vault_reset(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    confirm: String,
) -> CmdResult<()> {
    if confirm.trim() != RESET_WORD {
        return Err(format!("Zum Zurücksetzen bitte „{RESET_WORD}“ eingeben."));
    }
    if state.vault().is_none() {
        return Err(tresor::Error::NotFound.to_string());
    }
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        st.lock_all();
        st.reset_vault().map_err(|e| e.to_string())
    })
    .await
    .map_err(internal)??;
    crate::notify::forget(&app);
    crate::phone::forget(&app).await;
    crate::chat::forget(&app).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{ThemePref, UiPrefs};

    #[test]
    fn darstellung_und_mitteilungen_sichern_und_uebernehmen() {
        let alt = tempfile::tempdir().unwrap();
        let ui = UiPrefs {
            theme: ThemePref::Dark,
            list_width: 420,
            ..Default::default()
        };
        crate::ui::store(alt.path(), &ui).unwrap();
        let s: AppSettings = serde_json::from_value(app_settings(alt.path()).unwrap()).unwrap();

        // Neu installiert: alles kommt zurück.
        assert_eq!(merged(UiPrefs::default(), &s.ui), ui);
        // Hier schon gewählt: bleibt, nur der Rest kommt dazu.
        let hier = UiPrefs {
            theme: ThemePref::Light,
            ..Default::default()
        };
        let m = merged(hier, &s.ui);
        assert_eq!((m.theme, m.list_width), (ThemePref::Light, 420));
        // Fehlend oder ungültig: nichts ändert sich.
        for v in [
            serde_json::Value::Null,
            serde_json::json!({"theme": "bunt", "listWidth": 500}),
        ] {
            assert_eq!(merged(UiPrefs::default(), &v), UiPrefs::default());
        }
    }
}
