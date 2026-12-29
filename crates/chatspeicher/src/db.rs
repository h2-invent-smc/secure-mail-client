//! Zugang der Chat-Speicher zur Datenbank des Tresors.
//!
//! Upstream öffnet je Speicher eigene Dateien mit mehreren Verbindungen. Hier
//! läuft jeder Zugriff über [`Vault::with_conn`]: eine Datei, eine Verbindung,
//! kein weiterer Schlüssel. Sperre und Schlüsselerneuerung gelten damit ohne
//! Sonderweg auch für den Chat.

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::{Mutex, OwnedMutexGuard};
use tresor::Vault;

use crate::error::{Error, Result};

/// Zugang eines Speichers, gebunden an eine Entsperr-Sitzung.
#[derive(Clone)]
pub(crate) struct Db {
    conn: Connection,
    /// Reiht Schreibvorgänge eines Speichers, die aus mehreren Schritten
    /// bestehen, wie die Schreibverbindung in upstream.
    write: Arc<Mutex<Connection>>,
}

#[derive(Clone)]
pub(crate) struct Connection {
    vault: Arc<Vault>,
    session: u64,
    closed: Arc<AtomicBool>,
}

#[derive(Debug)]
pub(crate) enum InteractError {
    /// Gesperrt, Sitzung beendet oder Speicher geschlossen.
    Locked,
    /// Die Laufzeit wird beendet.
    Cancelled,
    Database(rusqlite::Error),
    Panic(Box<dyn Any + Send + 'static>),
}

impl Db {
    pub fn new(vault: Arc<Vault>, session: u64) -> Self {
        let conn = Connection {
            vault,
            session,
            closed: Arc::new(AtomicBool::new(false)),
        };
        Self {
            write: Arc::new(Mutex::new(conn.clone())),
            conn,
        }
    }

    pub fn read(&self) -> Result<Connection> {
        self.conn.check()?;
        Ok(self.conn.clone())
    }

    pub async fn write(&self) -> Result<OwnedMutexGuard<Connection>> {
        self.conn.check()?;
        let guard = self.write.clone().lock_owned().await;
        self.conn.check()?;
        Ok(guard)
    }

    /// Weist neue Zugriffe ab und wartet auf den laufenden Schreibvorgang.
    pub async fn close(&self) {
        self.conn.closed.store(true, Ordering::SeqCst);
        drop(self.write.lock().await);
    }

    pub fn reopen(&self) {
        self.conn.closed.store(false, Ordering::SeqCst);
    }
}

impl Connection {
    fn check(&self) -> Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Error::StoreClosed);
        }
        Ok(())
    }

    /// Führt `f` auf der Verbindung des Tresors aus, außerhalb der
    /// asynchronen Laufzeit. Sitzung und Sperre werden geprüft, während der
    /// Tresor die Verbindung hält: Nach einer Sperre läuft `f` nie.
    pub async fn interact<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut rusqlite::Connection) -> R + Send + 'static,
    ) -> Result<R, InteractError> {
        let this = self.clone();
        let done = tokio::task::spawn_blocking(move || {
            this.vault.with_conn(|conn, guard| {
                if guard.session() != this.session || this.closed.load(Ordering::SeqCst) {
                    return Err(tresor::Error::Locked);
                }
                Ok(f(conn))
            })
        })
        .await;
        match done {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(tresor::Error::Database(e))) => Err(InteractError::Database(e)),
            Ok(Err(_)) => Err(InteractError::Locked),
            Err(e) if e.is_panic() => Err(InteractError::Panic(e.into_panic())),
            Err(_) => Err(InteractError::Cancelled),
        }
    }
}
