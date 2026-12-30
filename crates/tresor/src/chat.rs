//! Datenbank des Matrix-Chats (#215): eigene Datei [`CHAT_DB_FILE`] mit eigener
//! Verbindung, damit Chat und Mail einander nicht aufhalten.
//!
//! Der Schlüssel ist zufällig und liegt nur in der Hauptdatenbank des Tresors.
//! Ohne entsperrten Tresor lässt sich der Chat deshalb nicht öffnen, und mit
//! dem Eintrag ist er gelöscht, auch wenn die Datei liegen bleibt.
//!
//! Reihenfolge der Mutexe: erst Hauptdatenbank, dann Chat. Eine Operation auf
//! dem Chat darf deshalb nie [`Vault::with_conn`] aufrufen.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::header::hex_encode;
use crate::kdf::{self, KEY_LEN};
use crate::vault::{CHAT_DB_FILE, Vault, db_files, open_db_with, rekey, remove_files};

const SETTING_KEY: &str = "chat_db_key";
/// Während einer Erneuerung der neue Schlüssel; welcher gilt, zeigt die Datei.
const SETTING_NEXT_KEY: &str = "chat_db_key_next";

/// Schrittweise Schema-Migrationen, genutzt von `crates/chatspeicher`.
const MIGRATIONS: &[&str] = &[
    include_str!("chat_schema.sql"),
    include_str!("chat_search.sql"),
];

type Key = Zeroizing<[u8; KEY_LEN]>;

#[derive(Default)]
pub(crate) struct ChatDb {
    conn: Mutex<Option<Connection>>,
    /// Kennung der offenen Chat-Sitzung, 0 = geschlossen.
    current: AtomicU64,
    /// Zuletzt vergebene Kennung; jede wird nur einmal vergeben.
    last: AtomicU64,
}

impl ChatDb {
    fn state(&self) -> MutexGuard<'_, Option<Connection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Weist neue Operationen ab, ohne auf die laufende zu warten.
    pub(crate) fn end_session(&self) {
        self.current.store(0, Ordering::SeqCst);
    }

    /// Wartet auf die laufende Operation und schließt die Verbindung.
    pub(crate) fn close(&self) {
        let mut st = self.state();
        self.end_session();
        if let Some(conn) = st.take() {
            let _ = conn.close();
        }
    }
}

impl Vault {
    /// Öffnet die Chat-Datenbank, beim ersten Mal wird sie angelegt. Liefert
    /// die Kennung der Chat-Sitzung für [`Vault::with_chat_conn`]. Sie gilt bis
    /// zur Sperre oder bis [`Vault::delete_chat`] und nie wieder danach.
    pub fn open_chat(&self) -> Result<u64> {
        self.with_conn(|main, _| {
            let mut st = self.chat.state();
            if st.is_none() {
                *st = Some(self.open_chat_db(main)?);
                let id = self.chat.last.fetch_add(1, Ordering::SeqCst) + 1;
                self.chat.current.store(id, Ordering::SeqCst);
            }
            Ok(self.chat.current.load(Ordering::SeqCst))
        })
    }

    /// Ist `session` die offene Chat-Sitzung?
    pub fn is_chat_session(&self, session: u64) -> bool {
        session != 0 && self.chat.current.load(Ordering::SeqCst) == session
    }

    /// Führt eine Operation auf der Chat-Datenbank aus, nur solange `session`
    /// gilt; sonst [`Error::Locked`]. Eine Sperre wartet, bis `f` fertig ist.
    pub fn with_chat_conn<R>(
        &self,
        session: u64,
        f: impl FnOnce(&mut Connection) -> Result<R>,
    ) -> Result<R> {
        let mut st = self.chat.state();
        if self.locking.load(Ordering::SeqCst) || !self.is_chat_session(session) {
            return Err(Error::Locked);
        }
        f(st.as_mut().ok_or(Error::Locked)?)
    }

    /// Gibt es Chat-Daten? Nur entsperrt.
    pub fn has_chat(&self) -> Result<bool> {
        self.with_conn(|main, _| Ok(load_key(main, SETTING_KEY)?.is_some()))
    }

    /// Löscht den Chat endgültig (Abmelden, Fernlöschung): zuerst den
    /// Schlüssel, dann die Dateien. Offene Speicher verlieren den Zugriff.
    pub fn delete_chat(&self) -> Result<()> {
        self.with_conn(|main, _| {
            self.chat.end_session();
            self.chat.close();
            durable(main, |c| {
                c.execute(
                    "DELETE FROM settings WHERE key IN (?1, ?2)",
                    [SETTING_KEY, SETTING_NEXT_KEY],
                )?;
                Ok(())
            })?;
            remove_files(db_files(self.dir(), CHAT_DB_FILE))
        })
    }

    fn open_chat_db(&self, main: &Connection) -> Result<Connection> {
        let path = self.dir().join(CHAT_DB_FILE);
        let Some(key) = load_key(main, SETTING_KEY)? else {
            // Reste ohne Schlüssel sind nicht mehr lesbar.
            remove_files(db_files(self.dir(), CHAT_DB_FILE))?;
            let key = kdf::random_bytes::<KEY_LEN>()?;
            durable(main, |c| store_key(c, SETTING_KEY, &key))?;
            return open_chat_file(&path, &key, true);
        };
        let next = load_key(main, SETTING_NEXT_KEY)?;
        let conn = match open_chat_file(&path, &key, !path.exists()) {
            // Unterbrochene Erneuerung nach dem Neuverschlüsseln.
            Err(Error::CorruptHeader) if next.is_some() => {
                let next = next.as_ref().ok_or(Error::CorruptHeader)?;
                let conn = open_chat_file(&path, next, false)?;
                promote(main)?;
                return Ok(conn);
            }
            other => other?,
        };
        if next.is_some() {
            main.execute("DELETE FROM settings WHERE key = ?1", [SETTING_NEXT_KEY])?;
        }
        Ok(conn)
    }

    /// Erneuert den Schlüssel des Chats, Teil von [`Vault::rotate_key`]. Bei
    /// Abbruch liegen alter und neuer Schlüssel in der Hauptdatenbank, und das
    /// nächste Öffnen nimmt den passenden.
    pub(crate) fn rotate_chat_key(&self, main: &Connection) -> Result<()> {
        if load_key(main, SETTING_KEY)?.is_none() {
            return Ok(());
        }
        let mut st = self.chat.state();
        // Geschlossen: nur für die Erneuerung öffnen.
        let mut temporary = None;
        let conn = match st.as_mut() {
            Some(c) => c,
            None => match self.open_chat_db(main) {
                Ok(c) => temporary.insert(c),
                // Unlesbarer Chat verhindert die Erneuerung des Tresors nicht.
                Err(Error::CorruptHeader) => return Ok(()),
                Err(e) => return Err(e),
            },
        };
        let key = kdf::random_bytes::<KEY_LEN>()?;
        durable(main, |c| store_key(c, SETTING_NEXT_KEY, &key))?;
        self.rotation_fault(11)?;
        rekey(conn, &key)?;
        // Dauerhaft auf der Platte, bevor der alte Schlüssel verschwindet.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        self.rotation_fault(12)?;
        promote(main)
    }
}

/// Die Datei kann wieder kleiner werden (Speichergrenze). Das muss feststehen,
/// bevor die erste Tabelle entsteht.
fn open_chat_file(path: &std::path::Path, key: &[u8; KEY_LEN], create: bool) -> Result<Connection> {
    open_db_with(
        path,
        key,
        create,
        "PRAGMA auto_vacuum = INCREMENTAL;",
        MIGRATIONS,
    )
}

fn load_key(main: &Connection, name: &str) -> Result<Option<Key>> {
    let hex: Option<String> = main
        .query_row("SELECT value FROM settings WHERE key = ?1", [name], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(hex) = hex.map(Zeroizing::new) else {
        return Ok(None);
    };
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    if hex.len() != 2 * KEY_LEN || !hex.is_ascii() {
        return Err(Error::CorruptHeader);
    }
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| Error::CorruptHeader)?;
    }
    Ok(Some(key))
}

fn store_key(main: &Connection, name: &str, key: &[u8; KEY_LEN]) -> Result<()> {
    let hex = Zeroizing::new(hex_encode(key));
    main.execute(
        "INSERT INTO settings(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [name, hex.as_str()],
    )?;
    Ok(())
}

/// Der neue Schlüssel ersetzt den alten, in einer Anweisung.
fn promote(main: &Connection) -> Result<()> {
    main.execute(
        "UPDATE OR REPLACE settings SET key = ?1 WHERE key = ?2",
        [SETTING_KEY, SETTING_NEXT_KEY],
    )?;
    Ok(())
}

/// Schreibt mit fsync. Sonst könnte nach einem Stromausfall der Schlüssel zu
/// einer schon verschlüsselten Datei fehlen (`synchronous = NORMAL`).
fn durable(main: &Connection, f: impl FnOnce(&Connection) -> Result<()>) -> Result<()> {
    main.execute_batch("PRAGMA synchronous = FULL;")?;
    let done = f(main);
    main.execute_batch("PRAGMA synchronous = NORMAL;")?;
    done
}
