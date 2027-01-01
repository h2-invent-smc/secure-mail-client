//! Befehle für Makros (gespeicherte Schritte, von Hand angewendet).
//!
//! Vertrauensgrenze: Die Oberfläche nennt nur Makro, Konto, Ordner und
//! Nachrichten. Texte, Empfänger, Schlüssel und Ziele bestimmt der Kern aus
//! dem Tresor (`mailkern::macros`). Ablauf: markieren, senden, verschieben.
//! Jeder Abschnitt setzt den vorigen voraus; eine Sperre bricht ab, und
//! nichts wird von selbst wiederholt.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use mailkern::macros::{self, Macro, Original, Step};
use mailkern::send::{self, Status};
use mailkern::store::{Db, VaultDb};
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::mail::{Resync, with_session};
use crate::{AppState, CmdResult};

fn kern(e: mailkern::Error) -> String {
    e.to_string()
}

fn db(state: &AppState) -> CmdResult<VaultDb> {
    state
        .vault()
        .and_then(VaultDb::new)
        .ok_or_else(|| tresor::Error::Locked.to_string())
}

#[tauri::command]
pub fn macros_list(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<Macro>> {
    db(&state)?.run(|c| macros::list(c)).map_err(kern)
}

#[tauri::command]
pub fn macros_save(state: State<'_, Arc<AppState>>, item: Macro) -> CmdResult<Macro> {
    db(&state)?.run(|c| macros::save(c, item)).map_err(kern)
}

#[tauri::command]
pub fn macros_delete(state: State<'_, Arc<AppState>>, id: String) -> CmdResult<()> {
    db(&state)?.run(|c| macros::delete(c, &id)).map_err(kern)
}

#[tauri::command]
pub fn macros_reorder(state: State<'_, Arc<AppState>>, id: String, up: bool) -> CmdResult<()> {
    db(&state)?
        .run(|c| macros::reorder(c, &id, up))
        .map_err(kern)
}

/// Ergebnis für eine Gruppe von Nachrichten (ein Konto, ein Ordner).
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroReport {
    /// Vollständig bearbeitete Nachrichten.
    done: Vec<i64>,
    /// Nachrichten, die den Ordner verlassen haben.
    moved: Vec<i64>,
    /// Vom Server angenommene Antworten und Weiterleitungen.
    sent: usize,
    /// Erster Fehler. Er betrifft nur Nachrichten, die in `done` fehlen.
    error: Option<String>,
}

impl MacroReport {
    fn fail(&mut self, e: String) {
        self.error.get_or_insert(e);
    }
}

/// Wendet ein Makro an. `Err`: Es wurde weder gesendet noch verschoben.
#[tauri::command]
pub async fn macro_run(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    id: String,
    account_id: String,
    folder_id: i64,
    message_ids: Vec<i64>,
) -> CmdResult<MacroReport> {
    let mut seen = HashSet::new();
    let ids: Vec<i64> = message_ids
        .into_iter()
        .filter(|i| seen.insert(*i))
        .collect();
    // Dieselbe Sitzung bis zum Schluss: Nach einer Sperre geht es auch dann
    // nicht weiter, wenn inzwischen wieder entsperrt wurde.
    let db = db(&state)?;
    let (m, target) = db
        .run(|c| {
            let m = macros::get(c, &id)?;
            let t = macros::prepare(c, &m, &account_id, folder_id, &ids)?;
            Ok((m, t))
        })
        .map_err(kern)?;

    if macros::marks(&m) {
        let (m, ids) = (m.clone(), ids.clone());
        with_session(
            &app,
            &state,
            &account_id,
            Resync::Folders(vec![folder_id]),
            move |db, s, acc| {
                Box::pin(async move { macros::mark(db, s, acc, folder_id, &ids, &m).await })
            },
        )
        .await?;
        db.check().map_err(kern)?;
    }

    let mut report = MacroReport::default();
    let ready = if m.sends() {
        send_all(&app, &state, &db, &m, &account_id, &ids, &mut report).await?
    } else {
        ids
    };

    let Some(target) = target.filter(|_| !ready.is_empty()) else {
        report.done = ready;
        return Ok(report);
    };
    if let Err(e) = db.check() {
        report.fail(kern(e));
        return Ok(report);
    }
    let moved = if target.account == account_id {
        let ids = ready.clone();
        with_session(
            &app,
            &state,
            &account_id,
            Resync::Folders(vec![folder_id, target.folder_id]),
            move |db, s, acc| {
                Box::pin(async move {
                    macros::move_within(db, s, acc, folder_id, &ids, target.folder_id).await
                })
            },
        )
        .await
        .map(|_| (ready, None))
    } else {
        crate::mail::transfer_messages(
            app.clone(),
            state.clone(),
            account_id.clone(),
            folder_id,
            ready,
            target.account,
            target.folder_id,
        )
        .await
        .map(|r| (r.moved, r.error))
    };
    // Ein zweiter Versuch würde erneut senden; das muss die Meldung sagen.
    let sent = report.sent > 0;
    let named = |e: String| {
        if sent {
            format!("Die E-Mails sind gesendet, aber nicht alle Nachrichten verschoben. {e}")
        } else {
            e
        }
    };
    match moved {
        Ok((ids, error)) => {
            report.moved.clone_from(&ids);
            report.done = ids;
            if let Some(e) = error {
                report.fail(named(e));
            }
        }
        Err(e) => report.fail(named(e)),
    }
    Ok(report)
}

/// Baut und sendet alle Nachrichten des Makros. Gibt die Originale zurück,
/// deren Versand vollständig angenommen wurde.
async fn send_all(
    app: &AppHandle,
    state: &State<'_, Arc<AppState>>,
    db: &VaultDb,
    m: &Macro,
    account_id: &str,
    ids: &[i64],
    report: &mut MacroReport,
) -> CmdResult<Vec<i64>> {
    // (Original, Einträge im Postausgang)
    let mut queued: Vec<(i64, Vec<i64>)> = Vec::new();
    for &mid in ids {
        match enqueue(state, db, m, account_id, mid).await {
            Ok(out) => queued.push((mid, out)),
            Err(e) => report.fail(e),
        }
        // Gesperrt: Nichts weiter vorbereiten, nichts senden.
        db.check().map_err(kern)?;
    }
    if queued.is_empty() {
        return Ok(Vec::new());
    }
    let all: Vec<i64> = queued.iter().flat_map(|(_, o)| o.clone()).collect();
    let status = deliver(app, state, db, account_id, &all).await;
    crate::mail::sync_soon(app, account_id);
    let status = match status {
        Ok(s) => s,
        Err(e) => {
            report.fail(e);
            return Ok(Vec::new());
        }
    };
    report.sent = status.iter().filter(|s| s.1 == Status::Accepted).count();
    let mut ready = Vec::new();
    for (mid, out) in queued {
        let bad = status
            .iter()
            .find(|(i, s, _)| out.contains(i) && *s != Status::Accepted);
        match bad {
            None => ready.push(mid),
            Some((_, s, e)) => report.fail(match (s, e) {
                (Status::Queued | Status::Sending, e) => format!(
                    "Noch nicht gesendet, die Nachricht wartet im Postausgang. {}",
                    e.as_deref().unwrap_or_default()
                )
                .trim_end()
                .to_owned(),
                (_, Some(e)) => e.clone(),
                _ => "Die Nachricht wurde nicht gesendet.".to_owned(),
            }),
        }
    }
    Ok(ready)
}

/// Baut die Nachrichten zu einem Original und legt sie gemeinsam ab.
async fn enqueue(
    state: &State<'_, Arc<AppState>>,
    db: &VaultDb,
    m: &Macro,
    account_id: &str,
    mid: i64,
) -> CmdResult<Vec<i64>> {
    let acc = account_id.to_owned();
    let forward = if m.steps.iter().any(|s| matches!(s, Step::Forward { .. })) {
        Some((
            crate::outbox::forward_info(state.clone(), acc.clone(), mid).await?,
            crate::drafts::forward_meta(db, &acc, mid)?,
            crate::outbox::forward_attachments(db, &acc, mid).await?,
        ))
    } else {
        None
    };
    let original = Original {
        reply: crate::outbox::reply_info(state.clone(), acc.clone(), mid).await?,
        reply_meta: crate::drafts::reply_meta(db, &acc, mid)?,
        forward,
    };
    let (db2, m) = (db.clone(), m.clone());
    // Signieren und Verschlüsseln rechnet, deshalb nicht im Async-Thread.
    crate::blocking(move || {
        db2.run(|c| {
            let sendings = macros::compose(c, &m, &acc, &original)?;
            macros::enqueue(c, &acc, mid, &sendings)
        })
        .map_err(kern)
    })
    .await
}

/// Ergebnis je Eintrag im Postausgang: Nummer, Stand, Meldung.
type Delivery = (i64, Status, Option<String>);

/// Stößt den Versand an und wartet auf das Ergebnis. Ein Eintrag kann
/// gerade von einem anderen Durchlauf gesendet werden; doppelt gesendet
/// wird nie, weil ihn nur einer beansprucht.
async fn deliver(
    app: &AppHandle,
    state: &Arc<AppState>,
    db: &VaultDb,
    account_id: &str,
    ids: &[i64],
) -> CmdResult<Vec<Delivery>> {
    const ROUNDS: usize = 5;
    let mut status = Vec::new();
    for round in 0..ROUNDS {
        if round > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let r = crate::outbox::process(app, state, account_id).await;
        status = db
            .run(|c| send::list(c, account_id))
            .map_err(kern)?
            .into_iter()
            .filter(|i| ids.contains(&i.id))
            .map(|i| (i.id, i.status, i.error))
            .collect();
        // Wartend mit Meldung: versucht und gescheitert, nicht drängeln.
        let open = status
            .iter_mut()
            .filter(|(_, s, e)| *s == Status::Sending || (*s == Status::Queued && e.is_none()));
        let mut pending = false;
        for (_, _, e) in open {
            pending = true;
            if let Err(msg) = &r {
                *e = Some(msg.clone());
            }
        }
        if !pending {
            break;
        }
    }
    Ok(status)
}
