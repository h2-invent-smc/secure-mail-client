//! Nachrichten in einen Ordner eines anderen Kontos verschieben.
//!
//! Zwischen zwei Konten gibt es kein gemeinsames `MOVE`. Ablauf je Nachricht:
//! Original vollständig vom Quellserver laden, per `APPEND` im Zielordner
//! ablegen und das Original erst nach dem `OK` des Zielservers entfernen.
//!
//! - Ein Abbruch (Netz, Sperre, Zeitgrenze) kann höchstens eine zusätzliche
//!   Kopie hinterlassen, nie eine Nachricht verlieren.
//! - Es wird bewusst nicht nach einer schon vorhandenen Kopie gesucht: Zeigen
//!   beide Konten auf dasselbe Postfach, wäre das gefundene „Duplikat“ das
//!   Original selbst.
//! - Ob das Original überhaupt sicher entfernt werden kann (UIDPLUS oder MOVE
//!   in den Papierkorb), steht vor dem ersten `APPEND` fest.
//! - Der Zielserver sieht nur, was auf dem Quellserver liegt: Verschlüsselte
//!   Nachrichten bleiben verschlüsselt.

use std::time::Duration;

use async_imap::types::{Fetch, Flag};
use futures::TryStreamExt;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::imap::ImapSession;
use crate::mime;
use crate::remove::{self, Plan};
use crate::store::{self, Db};
use crate::sync::{self, imap_err};

/// Höchste Dauer eines einzelnen Schritts (Laden, Ablegen, Entfernen).
const STEP_LIMIT: Duration = Duration::from_secs(300);

/// Vom Kern aus dem Tresor ermittelter Auftrag.
#[derive(Clone, Debug)]
pub struct Transfer {
    pub source_account: String,
    source: Plan,
    items: Vec<Item>,
    pub target_account: String,
    target_id: i64,
    target: String,
}

#[derive(Clone, Debug)]
struct Item {
    id: i64,
    uid: u32,
    message_id: Option<String>,
}

/// Ergebnis. `moved` sind die lokalen IDs der vollständig verschobenen
/// Nachrichten; `error` ist der erste Fehler (alle übrigen Nachrichten sind
/// im Quellordner noch vorhanden).
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub moved: Vec<i64>,
    pub error: Option<String>,
}

impl Report {
    fn fail(&mut self, e: &Error) {
        self.error.get_or_insert_with(|| e.to_string());
    }
}

/// Prüft Konten, Ordner und Nachrichten und ermittelt den Auftrag.
pub fn plan(
    conn: &Connection,
    source_account: &str,
    folder_id: i64,
    message_ids: &[i64],
    target_account: &str,
    target_id: i64,
) -> Result<Transfer> {
    if source_account == target_account {
        return Err(Error::InvalidInput(
            "Quelle und Ziel liegen im selben Konto",
        ));
    }
    let target = store::selectable_folder_name(conn, target_account, target_id)?;
    // Bestätigung „gegeben“: Hier wird nie ohne vorherige Kopie gelöscht.
    let source = remove::plan(conn, source_account, folder_id, message_ids, true)?;
    let mut items: Vec<Item> = Vec::with_capacity(message_ids.len());
    for &id in message_ids {
        let (uid, message_id) = conn
            .query_row(
                "SELECT uid, message_id FROM messages
                 WHERE id = ?1 AND account_id = ?2 AND folder_id = ?3",
                params![id, source_account, folder_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        if !items.iter().any(|i| i.id == id) {
            items.push(Item {
                id,
                uid,
                message_id,
            });
        }
    }
    Ok(Transfer {
        source_account: source_account.to_owned(),
        source,
        items,
        target_account: target_account.to_owned(),
        target_id,
        target,
    })
}

async fn step<T>(f: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(STEP_LIMIT, f)
        .await
        .map_err(|_| Error::Timeout)?
}

/// Führt den Auftrag aus. `Err`: Es wurde nichts übertragen. Fehler danach
/// stehen im [`Report`].
pub async fn execute<D: Db>(
    db: &D,
    from: &mut ImapSession,
    to: &mut ImapSession,
    t: &Transfer,
) -> Result<Report> {
    check(db, t)?;
    // Vorgemerkte Gelesen-Markierungen zuerst, damit sie mitwandern.
    step(sync::push_seen(from, &t.source_account, db)).await?;

    let caps = from.capabilities().await.map_err(imap_err)?;
    let uidplus = caps.has_str("UIDPLUS");
    let trash = t.source.trash.as_deref().filter(|_| caps.has_str("MOVE"));
    if !uidplus && trash.is_none() {
        return Err(Error::DeleteUnsupported);
    }
    let mbox = from.select(&t.source.folder).await.map_err(imap_err)?;
    if mbox.uid_validity != Some(t.source.uidvalidity) {
        return Err(Error::UidValidityChanged);
    }
    let permanent = step(target_flags(to, &t.target)).await?;

    let mut report = Report::default();
    let mut arrived = Vec::new();
    for item in &t.items {
        match step(load(from, item.uid)).await {
            Ok((raw, flags, date)) => {
                // Gesperrt oder alte Sitzung: nichts auf dem Server verändern.
                if let Err(e) = check(db, t) {
                    report.fail(&e);
                    return Ok(report);
                }
                let flags = append_flags(&flags, &permanent);
                if let Err(e) = step(append(to, &t.target, &flags, date.as_deref(), &raw)).await {
                    let e = match e {
                        Error::Timeout => Error::TransferUnclear,
                        e => e,
                    };
                    // Der Zustand der Verbindung zum Ziel ist jetzt unklar.
                    report.fail(&e);
                    return Ok(report);
                }
            }
            // Betrifft nur diese Nachricht; die übrigen gehen weiter.
            Err(e @ (Error::NotFound | Error::MessageTooLarge)) => {
                report.fail(&e);
                continue;
            }
            Err(e) => {
                report.fail(&e);
                break;
            }
        }
        arrived.extend(item.message_id.as_deref());

        // Ab hier liegt die Nachricht sicher im Ziel.
        let removed = async {
            check(db, t)?;
            step(remove_original(from, item.uid, uidplus, trash)).await
        }
        .await;
        if removed.is_err() {
            report.fail(&Error::TransferOriginalKept);
            break;
        }
        report.moved.push(item.id);
        if let Err(e) = db.run(|c| {
            store::delete_uids(
                c,
                &t.source_account,
                t.source.folder_id,
                t.source.uidvalidity,
                &[item.uid],
            )
        }) {
            report.fail(&e);
            break;
        }
    }
    // Bestmöglich: Der nächste Abgleich holt sonst alles im Umfang des Kontos.
    let _ = step(fetch_copies(db, to, t, &arrived)).await;
    Ok(report)
}

/// Sitzung gültig und beide Ordner noch vorhanden?
fn check<D: Db>(db: &D, t: &Transfer) -> Result<()> {
    db.run(|c| {
        store::folder_uidvalidity(c, &t.source_account, t.source.folder_id)?;
        store::selectable_folder_name(c, &t.target_account, t.target_id).map(|_| ())
    })
}

/// Markierungen, die der Zielordner dauerhaft annimmt. Danach ist kein
/// Ordner mehr gewählt: Sonst könnten Statusmeldungen des Ordners zwischen
/// `APPEND` und die Fortsetzungsanfrage geraten.
async fn target_flags(to: &mut ImapSession, folder: &str) -> Result<Vec<Flag<'static>>> {
    let flags = to.select(folder).await.map_err(imap_err)?.permanent_flags;
    // `CLOSE` entfernt nur bei schreibendem Zugriff gelöschte Nachrichten.
    to.examine(folder).await.map_err(imap_err)?;
    to.close().await.map_err(imap_err)?;
    Ok(flags)
}

/// Markierungen für `APPEND`: Systemmarkierungen ohne `\Deleted`, eigene
/// Schlüsselwörter (Labels) nur, wenn das Ziel sie dauerhaft annimmt.
fn append_flags(flags: &str, permanent: &[Flag<'_>]) -> String {
    let keyword_ok = |k: &str| {
        permanent.iter().any(|p| match p {
            Flag::MayCreate => true,
            Flag::Custom(c) => c.eq_ignore_ascii_case(k),
            _ => false,
        })
    };
    let v: Vec<&str> = flags
        .split_whitespace()
        .filter(|f| *f != "\\Deleted" && (f.starts_with('\\') || keyword_ok(f)))
        .collect();
    format!("({})", v.join(" "))
}

type Loaded = (Vec<u8>, String, Option<String>);

/// Lädt die Nachricht unverändert, mit Markierungen und Eingangsdatum.
async fn load(from: &mut ImapSession, uid: u32) -> Result<Loaded> {
    let set = uid.to_string();
    let head: Vec<Fetch> = from
        .uid_fetch(&set, "(UID RFC822.SIZE)")
        .await
        .map_err(imap_err)?
        .try_collect()
        .await
        .map_err(imap_err)?;
    let size = head
        .iter()
        .find(|f| f.uid == Some(uid))
        .ok_or(Error::NotFound)?
        .size
        .ok_or(Error::Protocol)?;
    if size as usize > mime::MAX_MESSAGE {
        return Err(Error::MessageTooLarge);
    }
    let full: Vec<Fetch> = from
        .uid_fetch(&set, "(UID FLAGS INTERNALDATE BODY.PEEK[])")
        .await
        .map_err(imap_err)?
        .try_collect()
        .await
        .map_err(imap_err)?;
    let f = full
        .iter()
        .find(|f| f.uid == Some(uid) && f.body().is_some())
        .ok_or(Error::NotFound)?;
    let raw = f.body().unwrap_or_default().to_vec();
    if raw.len() > mime::MAX_MESSAGE {
        return Err(Error::MessageTooLarge);
    }
    // Ohne Inhalt gibt es nichts zu übertragen; das Original bleibt.
    if raw.is_empty() {
        return Err(Error::Protocol);
    }
    let date = f
        .internal_date()
        .map(|d| d.format("\"%d-%b-%Y %H:%M:%S %z\"").to_string());
    Ok((raw, sync::flags_string(f.flags()), date))
}

/// `Ok` nur nach dem `OK` des Zielservers.
async fn append(
    to: &mut ImapSession,
    folder: &str,
    flags: &str,
    date: Option<&str>,
    raw: &[u8],
) -> Result<()> {
    use async_imap::error::Error as E;
    to.append(folder, Some(flags), date, raw)
        .await
        .map_err(|e| match e {
            E::No(_) | E::Bad(_) | E::Append => Error::TransferRefused,
            _ => Error::TransferUnclear,
        })
}

/// Entfernt das Original und prüft, dass es wirklich weg ist.
async fn remove_original(
    from: &mut ImapSession,
    uid: u32,
    uidplus: bool,
    trash: Option<&str>,
) -> Result<()> {
    let set = uid.to_string();
    match trash {
        _ if uidplus => remove::mark_and_expunge(from, &set).await?,
        Some(trash) => from.uid_mv(&set, trash).await.map_err(imap_err)?,
        None => return Err(Error::DeleteUnsupported),
    }
    let left = from
        .uid_search(format!("UID {set}"))
        .await
        .map_err(imap_err)?;
    if left.contains(&uid) {
        return Err(Error::TransferOriginalKept);
    }
    Ok(())
}

/// Holt die neuen Kopien gleich in den Tresor. Nötig, weil der Abgleich nur
/// Nachrichten im eingestellten Zeitraum des Zielkontos lädt: Eine ältere
/// Nachricht wäre nach dem Verschieben sonst nicht mehr zu sehen.
async fn fetch_copies<D: Db>(
    db: &D,
    to: &mut ImapSession,
    t: &Transfer,
    message_ids: &[&str],
) -> Result<()> {
    if message_ids.is_empty() {
        return Ok(());
    }
    let (account, folder) = (t.target_account.as_str(), t.target_id);
    let mbox = to.examine(&t.target).await.map_err(imap_err)?;
    let known = db.run(|c| store::folder_uidvalidity(c, account, folder))?;
    // Noch nie abgeglichen oder neu angelegt: Der Abgleich übernimmt.
    let Some(uidvalidity) = mbox.uid_validity.filter(|v| known == Some(*v)) else {
        return Ok(());
    };
    let local = db.run(|c| store::local_uids(c, account, folder))?;
    let mut uids = Vec::new();
    for id in message_ids {
        // Die gerade abgelegte Kopie hat die höchste UID.
        let Ok(hits) = crate::server_drafts::find(to, id).await else {
            continue;
        };
        uids.extend(hits.into_iter().max().filter(|u| !local.contains(u)));
    }
    uids.sort_unstable();
    uids.dedup();
    sync::download(to, account, folder, uidvalidity, &uids, db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markierungen_fuer_das_ziel() {
        let all = [Flag::Seen, Flag::MayCreate];
        let none = [Flag::Seen];
        let own = [Flag::Custom("$forwarded".into())];
        let f = "\\Deleted \\Flagged \\Seen $Forwarded rechnung";
        assert_eq!(
            append_flags(f, &all),
            "(\\Flagged \\Seen $Forwarded rechnung)"
        );
        assert_eq!(append_flags(f, &none), "(\\Flagged \\Seen)");
        assert_eq!(append_flags(f, &own), "(\\Flagged \\Seen $Forwarded)");
        assert_eq!(append_flags("", &all), "()");
    }
}
