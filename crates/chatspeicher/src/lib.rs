//! Speicher des Matrix-SDK im Tresor.
//!
//! Zustand, Verlauf, Medien und Schlüssel des Chats liegen in der
//! SQLCipher-Datenbank des Tresors. Die Speicherlogik stammt aus
//! `matrix-sdk-sqlite`; Herkunft, Änderungen und das Vorgehen bei einer neuen
//! SDK-Version stehen in `UPSTREAM.md`.

#![forbid(unsafe_code)]

mod crypto_store;
mod db;
mod error;
mod event_cache_store;
mod media_store;
#[cfg(test)]
mod pruefreihe;
mod state_store;
mod utils;

pub use crypto_store::SqliteCryptoStore as CryptoStore;
pub use error::Error;
pub use event_cache_store::SqliteEventCacheStore as EventCacheStore;
pub use media_store::SqliteMediaStore as MediaStore;
pub use state_store::SqliteStateStore as StateStore;

use tresor::Vault;

/// Löscht alle Chat-Daten aus dem Tresor (Abmelden, Fernlöschung), alles oder
/// nichts. Vorher müssen die Speicher geschlossen sein.
pub fn clear(vault: &Vault) -> tresor::Result<()> {
    vault.with_conn(|conn, _| {
        let txn = conn.transaction()?;
        for table in tables(&txn)? {
            // Namen aus dem eigenen Schema, keine fremde Eingabe.
            txn.execute(&format!("DELETE FROM \"{table}\""), [])?;
        }
        txn.commit()?;
        Ok(())
    })
}

/// Liegen Chat-Daten im Tresor?
pub fn is_empty(vault: &Vault) -> tresor::Result<bool> {
    vault.with_conn(|conn, _| {
        for table in tables(conn)? {
            let sql = format!("SELECT EXISTS (SELECT 1 FROM \"{table}\")");
            if conn.query_row(&sql, [], |r| r.get(0))? {
                return Ok(false);
            }
        }
        Ok(true)
    })
}

/// Tabellen des SDK-Speichers laut Schema (`chat_schema.sql`).
fn tables(conn: &rusqlite::Connection) -> tresor::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table'
         AND (name GLOB 'chat_crypto_*' OR name GLOB 'chat_state_*'
              OR name GLOB 'chat_event_cache_*' OR name GLOB 'chat_media_*')",
    )?;
    let names = stmt.query_map([], |r| r.get(0))?;
    Ok(names.collect::<Result<_, _>>()?)
}
