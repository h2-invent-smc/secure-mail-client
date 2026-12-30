//! Speicher des Matrix-SDK im Tresor.
//!
//! Zustand, Verlauf, Medien und Schlüssel des Chats liegen in der eigenen
//! SQLCipher-Datenbank `chat.db` des Tresors. Die Speicherlogik stammt aus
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
pub mod search;
mod state_store;
mod utils;

pub use crypto_store::SqliteCryptoStore as CryptoStore;
pub use error::Error;
pub use event_cache_store::SqliteEventCacheStore as EventCacheStore;
pub use media_store::SqliteMediaStore as MediaStore;
pub use search::Search;
pub use state_store::SqliteStateStore as StateStore;

use tresor::Vault;

/// Löscht alle Chat-Daten samt Schlüssel (Abmelden, Fernlöschung). Offene
/// Speicher verlieren den Zugriff, verspätete Schreibvorgänge scheitern.
pub fn clear(vault: &Vault) -> tresor::Result<()> {
    vault.delete_chat()
}

/// Gibt es keinen Chat im Tresor?
pub fn is_empty(vault: &Vault) -> tresor::Result<bool> {
    Ok(!vault.has_chat()?)
}
