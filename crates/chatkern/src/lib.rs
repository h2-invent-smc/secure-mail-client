//! Matrix-Chat des Secure Mailclient (#215).
//!
//! Schritt 1: Verbindung zum Homeserver und Speicher im Tresor, gebunden an
//! eine Entsperr-Sitzung. Anmeldung, Räume und Oberfläche folgen.
//!
//! Schutzgrenzen:
//! - Nachrichten, Chat-Schlüssel, Zustand und Medien liegen nur im Tresor.
//! - Nur HTTPS, Zertifikatsprüfung nach `docs/tls-profil.md`, keine
//!   Weiterleitungen. Der Chat verbindet sich direkt, nicht über den Relay.
//! - Geräte, die ihr Besitzer nicht bestätigt hat, erhalten keine
//!   Nachrichtenschlüssel.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use matrix_sdk::Client;
use matrix_sdk::config::StoreConfig;
use matrix_sdk::cross_process_lock::CrossProcessLockConfig;
use matrix_sdk::encryption::EncryptionSettings;
use matrix_sdk_base::crypto::CollectStrategy;
use tresor::Vault;
use url::Url;

pub use chatspeicher::{clear, is_empty};

const TIMEOUT: Duration = Duration::from_secs(60);

/// Fehler des Chats. Die Texte enthalten keine Inhalte, Namen oder Adressen.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("Der Tresor ist gesperrt.")]
    Locked,
    #[error("Die Adresse des Matrix-Servers ist ungültig. Erlaubt ist nur https.")]
    InvalidServer,
    #[error("Die sichere Verbindung (TLS) ist nicht möglich.")]
    Tls,
    #[error("Der Chat-Speicher im Tresor lässt sich nicht öffnen.")]
    Store,
    #[error("Der Matrix-Server ist nicht erreichbar oder antwortet nicht richtig.")]
    Connect,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Eine Chat-Verbindung, gebunden an die Chat-Sitzung, in der sie entstand. Nach
/// einer Sperre lehnt der Speicher jeden Zugriff ab; der Aufrufer verwirft
/// die Verbindung dann mit [`Chat::close`] und öffnet nach dem Entsperren
/// eine neue.
pub struct Chat {
    client: Client,
    vault: Arc<Vault>,
    session: u64,
}

impl Chat {
    /// Öffnet Speicher und Verbindung zu `homeserver`. `tls` enthält die
    /// Zertifikatsprüfung der App (`mailkern::tls::client_config`).
    pub async fn open(
        vault: Arc<Vault>,
        homeserver: &Url,
        tls: rustls::ClientConfig,
    ) -> Result<Chat> {
        check_url(homeserver)?;
        let session = vault.open_chat().map_err(|e| match e {
            tresor::Error::Locked => Error::Locked,
            _ => Error::Store,
        })?;
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent("SecureMailclient")
            .build()
            .map_err(|_| Error::Tls)?;
        let media = chatspeicher::MediaStore::open(vault.clone(), session)
            .await
            .map_err(|_| Error::Store)?;
        // Nur ein Prozess nutzt den Tresor.
        let locks = CrossProcessLockConfig::SingleProcess;
        let stores = StoreConfig::new(locks.clone())
            .state_store(chatspeicher::StateStore::open(vault.clone(), session))
            .crypto_store(chatspeicher::CryptoStore::open(vault.clone(), session))
            .event_cache_store(chatspeicher::EventCacheStore::open(vault.clone(), session))
            .media_store(media);
        let client = Client::builder()
            .homeserver_url(homeserver)
            .disable_well_known_lookup(true)
            .http_client(http)
            .store_config(stores)
            .cross_process_store_config(locks)
            .with_room_key_recipient_strategy(CollectStrategy::IdentityBasedStrategy)
            .with_encryption_settings(EncryptionSettings {
                auto_enable_cross_signing: true,
                ..Default::default()
            })
            .build()
            .await
            .map_err(|_| Error::Connect)?;
        let chat = Chat {
            client,
            vault,
            session,
        };
        chat.check()?;
        Ok(chat)
    }

    /// Fragt den Homeserver nach seinen Fähigkeiten: erreichbar, vertrauenswürdig
    /// und ein Matrix-Server?
    pub async fn probe(&self) -> Result<()> {
        self.check()?;
        self.client
            .fetch_server_versions(None)
            .await
            .map_err(|_| Error::Connect)?;
        self.check()
    }

    /// Das SDK, nur solange die Sitzung gilt.
    pub fn client(&self) -> Result<&Client> {
        self.check()?;
        Ok(&self.client)
    }

    /// Verwirft die Verbindung samt Schlüsseln im Arbeitsspeicher.
    pub fn close(self) {}

    fn check(&self) -> Result<()> {
        if self.vault.is_chat_session(self.session) {
            Ok(())
        } else {
            Err(Error::Locked)
        }
    }
}

fn check_url(url: &Url) -> Result<()> {
    let plain = url.scheme() == "https"
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    if plain {
        Ok(())
    } else {
        Err(Error::InvalidServer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_https_ohne_zugangsdaten() {
        for ok in ["https://matrix.example.org", "https://example.org:8448/"] {
            assert!(check_url(&Url::parse(ok).unwrap()).is_ok(), "{ok}");
        }
        for bad in [
            "http://matrix.example.org",
            "http://127.0.0.1:8008",
            "https://name:geheim@example.org",
            "https://example.org/?token=x",
            "file:///etc/passwd",
        ] {
            assert!(check_url(&Url::parse(bad).unwrap()).is_err(), "{bad}");
        }
    }
}
