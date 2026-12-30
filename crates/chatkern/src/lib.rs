//! Matrix-Chat des Secure Mailclient (#215).
//!
//! Verbindung zum Homeserver und Speicher im Tresor, gebunden an eine
//! Entsperr-Sitzung ([`Chat`]), Anmeldung ([`login`]), dauerhafte Verbindung
//! ([`connection`]), Raumliste ([`rooms`]), Verlauf ([`timeline`]) und Suche
//! ([`search`]).
//!
//! Schutzgrenzen:
//! - Nachrichten, Chat-Schlüssel, Zustand und Medien liegen nur im Tresor.
//! - Nur HTTPS, Zertifikatsprüfung nach `docs/tls-profil.md`, keine
//!   Weiterleitungen, direkt oder auf Wunsch nur über den Relay ([`Net`]).
//! - Geräte, die ihr Besitzer nicht bestätigt hat, erhalten keine
//!   Nachrichtenschlüssel.

#![forbid(unsafe_code)]
// Tief geschachtelte Futures des SDK.
#![recursion_limit = "256"]

pub mod alerts;
pub mod avatar;
pub mod connection;
pub mod files;
pub mod format;
mod http;
pub mod login;
pub mod manage;
mod media;
pub mod rooms;
pub mod search;
pub mod spaces;
pub mod talk;
mod text;
pub mod timeline;
pub mod trust;

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use matrix_sdk::Client;
use matrix_sdk::config::{RequestConfig, StoreConfig};
use matrix_sdk::cross_process_lock::CrossProcessLockConfig;
use matrix_sdk::encryption::{BackupDownloadStrategy, EncryptionSettings};
use matrix_sdk::notification_settings::NotificationSettings;
use matrix_sdk::ruma::{OwnedDeviceId, OwnedRoomId, OwnedUserId};
use matrix_sdk::{AuthSession, SessionMeta, SessionTokens};
use matrix_sdk_base::crypto::CollectStrategy;
use serde::{Deserialize, Serialize};
use tokio::sync::{OnceCell, watch};
use tresor::Vault;
use url::Url;
use zeroize::Zeroizing;

pub use chatspeicher::{clear, is_empty};
pub use reqwest::Proxy;
pub use rustls::ClientConfig as TlsConfig;

/// Zertifikatsprüfung und Weg ins Netz.
pub struct Net {
    pub tls: TlsConfig,
    /// Alle Verbindungen gehen hierüber, nie daran vorbei. `None`: direkt.
    pub proxy: Option<Proxy>,
}

impl From<TlsConfig> for Net {
    fn from(tls: TlsConfig) -> Net {
        Net { tls, proxy: None }
    }
}

const TIMEOUT: Duration = Duration::from_secs(90);
pub(crate) const USER_AGENT: &str = "SecureMailclient";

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
    #[error("Das Zertifikat des Matrix-Servers ist ungültig oder nicht vertrauenswürdig.")]
    Certificate,
    #[error(
        "Unter dieser Adresse ist kein Matrix-Server zu finden. Bitte die Schreibweise prüfen oder die Adresse des Homeservers eingeben, z. B. matrix.example.org."
    )]
    NoServer,
    #[error("Dieser Matrix-Server bietet weder die Anmeldung im Browser noch mit Passwort an.")]
    NoLogin,
    #[error("Benutzername oder Passwort ist falsch, oder das Konto ist gesperrt.")]
    BadLogin,
    #[error("Zu viele Versuche. Bitte in einigen Minuten erneut anmelden.")]
    TooMany,
    #[error("Die Anmeldung wurde abgelehnt oder abgebrochen.")]
    LoginFailed,
    #[error("Die Anmeldung im Browser lässt sich nicht starten.")]
    Browser,
    #[error("Die Anmeldung im Browser wurde nach fünf Minuten beendet.")]
    BrowserTimeout,
    #[error("Das war ein anderes Matrix-Konto. Bitte zuerst das bisherige Konto abmelden.")]
    OtherAccount,
    #[error("Diesen Raum gibt es nicht mehr.")]
    NoRoom,
    #[error("Die Einladung lässt sich gerade nicht annehmen.")]
    Join,
    #[error("Die Einladung lässt sich gerade nicht ablehnen.")]
    Decline,
    #[error("Ältere Nachrichten lassen sich gerade nicht laden.")]
    Older,
    #[error("Diese Stelle lässt sich gerade nicht laden. Ältere Stellen liefert der Server.")]
    Place,
    #[error("Die Nachricht ist zu lang.")]
    TooLong,
    #[error("Die Nachricht lässt sich nicht senden.")]
    Send,
    #[error("Diese Nachricht gibt es nicht mehr.")]
    NoMessage,
    #[error("Weiterleiten lassen sich nur gesendete Texte und Dateien.")]
    Forward,
    #[error("Die Nachricht lässt sich gerade nicht ändern.")]
    Change,
    #[error("Die Matrix-Adresse ist ungültig, z. B. @name:example.org.")]
    BadAddress,
    #[error("Der Chat mit dieser Person lässt sich nicht anlegen.")]
    Invite,
    #[error(
        "Dieses Gerät ist noch nicht bestätigt. In verschlüsselten Räumen kann es deshalb nicht senden."
    )]
    Unconfirmed,
    #[error("Die Nachricht lässt sich gerade nicht melden.")]
    Report,
    #[error("Die Liste der blockierten Personen lässt sich gerade nicht ändern.")]
    Block,
    #[error(
        "Der Direktchat mit dieser Person ist nicht verschlüsselt. Bitte den Raum unter „Chats“ auswählen."
    )]
    OpenDirect,
    #[error("Der Raum braucht einen Namen.")]
    NoName,
    #[error("Der Raum lässt sich gerade nicht anlegen.")]
    Create,
    #[error("Das ist keine Raumadresse, z. B. #name:example.org.")]
    BadRoom,
    #[error("Der Servername ist ungültig, z. B. example.org.")]
    BadServer,
    #[error("Das Verzeichnis dieses Servers ist nicht erreichbar.")]
    Directory,
    #[error("Das hat nicht geklappt. Vielleicht fehlt das Recht dazu oder die Verbindung.")]
    Manage,
    #[error("Das Bild lässt sich nicht laden.")]
    Picture,
    #[error("Die Datei lässt sich nicht laden.")]
    File,
    #[error("Die Datei ist zu groß. Der Matrix-Server nimmt höchstens {0} MB an.")]
    TooBig(u64),
    #[error("Die Datei ist zu groß, um sie so zu laden (höchstens {0} MB).")]
    TooLarge(u64),
    #[error("Der Absender nennt keine Größe. Die Datei lädt erst auf Klick.")]
    NoSize,
    #[error("Der Wiederherstellungsschlüssel ist falsch oder unvollständig.")]
    BadKey,
    #[error("Für dieses Konto ist kein Wiederherstellungsschlüssel eingerichtet.")]
    NoKey,
    #[error(
        "Auf dem Server liegt schon eine Sicherung aus einer anderen App. Bitte dieses Gerät mit deren Wiederherstellungsschlüssel verbinden."
    )]
    OtherBackup,
    #[error("Diese Person hat noch kein Gerät mit Verschlüsselung angemeldet.")]
    NoIdentity,
    #[error("Der Matrix-Server lässt das Zurücksetzen nur in einer anderen App zu.")]
    NoReset,
    #[error("Dieser Vergleich läuft nicht mehr.")]
    NoCompare,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Token einer Sitzung. Sie liegen nur im Schlüsselbund.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access: Zeroizing<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tokens(…)")
    }
}

impl Tokens {
    pub(crate) fn from_sdk(t: SessionTokens) -> Tokens {
        Tokens {
            access: Zeroizing::new(t.access_token),
            refresh: t.refresh_token.map(Zeroizing::new),
        }
    }

    /// Aus dem Eintrag im Schlüsselbund.
    pub fn from_json(s: &str) -> Option<Tokens> {
        serde_json::from_str(s)
            .ok()
            .filter(|t: &Tokens| !t.access.is_empty())
    }

    pub fn to_json(&self) -> Zeroizing<String> {
        Zeroizing::new(serde_json::to_string(self).unwrap_or_default())
    }
}

/// Angemeldete Sitzung dieses Geräts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub homeserver: Url,
    pub user_id: String,
    pub device_id: String,
    /// Kennung der App beim Anmeldedienst; nur mit Anmeldung im Browser.
    pub client_id: Option<String>,
    pub tokens: Tokens,
}

impl Session {
    pub(crate) fn to_sdk(&self) -> Result<AuthSession> {
        use matrix_sdk::authentication::matrix::MatrixSession;
        use matrix_sdk::authentication::oauth::{ClientId, OAuthSession, UserSession};
        let meta = SessionMeta {
            user_id: OwnedUserId::try_from(self.user_id.as_str()).map_err(|_| Error::Store)?,
            device_id: OwnedDeviceId::from(self.device_id.as_str()),
        };
        let tokens = SessionTokens {
            access_token: self.tokens.access.to_string(),
            refresh_token: self.tokens.refresh.as_ref().map(|t| t.to_string()),
        };
        Ok(match &self.client_id {
            Some(id) => AuthSession::OAuth(Box::new(OAuthSession {
                client_id: ClientId::new(id.clone()),
                user: UserSession { meta, tokens },
            })),
            None => AuthSession::Matrix(MatrixSession { meta, tokens }),
        })
    }
}

/// Speichert erneuerte Token sofort (Schlüsselbund). Der alte Satz gilt danach
/// nicht mehr.
pub type SaveTokens = Box<dyn Fn(&Tokens) -> bool + Send + Sync>;

/// Eine Chat-Verbindung, gebunden an die Chat-Sitzung, in der sie entstand. Nach
/// einer Sperre lehnt der Speicher jeden Zugriff ab; der Aufrufer verwirft
/// die Verbindung dann mit [`Chat::close`] und öffnet nach dem Entsperren
/// eine neue.
pub struct Chat {
    client: Client,
    /// Für Medien; dieselben Regeln wie für das SDK.
    http: reqwest::Client,
    vault: Arc<Vault>,
    session: u64,
    homeserver: Url,
    /// Geöffneter Raum: Der Abgleich holt ihn vollständig.
    focus: watch::Sender<Option<OwnedRoomId>>,
    search: chatspeicher::Search,
    /// Beim Öffnen blieb nach dem Aufräumen mehr als das Ziel belegt.
    tight: bool,
    media: chatspeicher::MediaStore,
    /// Art geladener Dateien nach ihrem Inhalt, je Adresse.
    kinds: std::sync::Mutex<std::collections::HashMap<String, files::Kind>>,
    /// So viele Vergleiche laufen gerade über einen Raum.
    comparing: AtomicUsize,
    /// Mitteilungsregeln des Kontos; hält sich selbst aktuell.
    rules: OnceCell<NotificationSettings>,
    setup: Setup,
}

impl Chat {
    /// Öffnet Speicher und Verbindung zu `homeserver`. `net` enthält die
    /// Zertifikatsprüfung der App (`mailkern::tls::client_config`). Belegt der
    /// Chat mehr als `limit`, räumt er vorher auf.
    pub async fn open(
        vault: Arc<Vault>,
        homeserver: &Url,
        net: impl Into<Net>,
        limit: search::Limit,
    ) -> Result<Chat> {
        check_url(homeserver)?;
        let session = vault.open_chat().map_err(|e| match e {
            tresor::Error::Locked => Error::Locked,
            _ => Error::Store,
        })?;
        let search = chatspeicher::Search::open(vault.clone(), session);
        let mut tight = false;
        if let Some(max) = limit.bytes() {
            // Nur jetzt: Danach hält das SDK den Verlauf im Arbeitsspeicher.
            let trim = search.trim(max, search::goal(max)).await;
            tight = !trim.map_err(|_| Error::Store)?;
        }
        let http = http::builder(net.into())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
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
            .media_store(media.clone());
        let client = Client::builder()
            .homeserver_url(homeserver)
            .disable_well_known_lookup(true)
            .http_client(http.clone())
            .store_config(stores)
            // Störungen zeigt der Status; erneut versucht es `connection`.
            .request_config(RequestConfig::new().disable_retry())
            .handle_refresh_tokens()
            .cross_process_store_config(locks)
            .with_room_key_recipient_strategy(CollectStrategy::IdentityBasedStrategy)
            .with_encryption_settings(EncryptionSettings {
                auto_enable_cross_signing: true,
                // Fehlt ein Schlüssel, holt das SDK ihn aus der Sicherung.
                backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
                ..Default::default()
            })
            .build()
            .await
            .map_err(|_| Error::Connect)?;
        let chat = Chat {
            client,
            http,
            vault,
            session,
            homeserver: homeserver.clone(),
            focus: watch::Sender::new(None),
            search,
            tight,
            media,
            kinds: Default::default(),
            comparing: AtomicUsize::new(0),
            rules: OnceCell::new(),
            setup: Setup::new()?,
        };
        chat.check()?;
        Ok(chat)
    }

    /// Legt fest, wohin erneuerte Token gehen; einmal, vor der ersten Anfrage
    /// der Sitzung.
    pub fn on_new_tokens(&self, save: SaveTokens) -> Result<()> {
        self.client
            .set_session_callbacks(
                // Nur für mehrere Prozesse; hier gibt es einen.
                Box::new(|c| c.session_tokens().ok_or_else(|| "keine Sitzung".into())),
                Box::new(move |c| {
                    let t = c.session_tokens().ok_or("keine Sitzung")?;
                    save(&Tokens::from_sdk(t))
                        .then_some(())
                        .ok_or_else(|| "nicht gespeichert".into())
                }),
            )
            .map_err(|_| Error::Store)
    }

    /// Fragt den Homeserver nach seinen Fähigkeiten: erreichbar, vertrauenswürdig
    /// und ein Matrix-Server?
    pub async fn probe(&self) -> Result<()> {
        self.check()?;
        self.client.fetch_server_versions(None).await.map_err(|e| {
            if is_certificate(&e) {
                Error::Certificate
            } else {
                Error::Connect
            }
        })?;
        self.check()
    }

    /// Das SDK, nur solange die Sitzung gilt.
    pub fn client(&self) -> Result<&Client> {
        self.check()?;
        Ok(&self.client)
    }

    /// Mitteilungsregeln. Eine frisch geladene Fassung kennte eigene Änderungen
    /// erst nach dem nächsten Abgleich.
    pub(crate) async fn rules(&self) -> Result<&NotificationSettings> {
        self.check()?;
        let load = || self.client.notification_settings();
        Ok(self.rules.get_or_init(load).await)
    }

    /// Kein Raum ist mehr geöffnet.
    pub fn idle(&self) {
        self.focus.send_replace(None);
    }

    /// Verwirft die Verbindung samt Schlüsseln im Arbeitsspeicher.
    pub fn close(self) {}

    /// Führt eine Anfrage nur aus, solange die Sitzung gilt. Nach einer Sperre
    /// endet sie sofort und schickt nichts mehr.
    async fn bound<T>(&self, f: impl Future<Output = T>) -> Result<T> {
        bound(|| self.check().is_ok(), f).await
    }

    /// Wie [`Chat::bound`], für An- und Wiederanmeldung. Was das SDK dabei im
    /// Hintergrund startet, endet mit dieser Verbindung.
    async fn begin<T>(&self, f: impl Future<Output = T>) -> Result<T> {
        self.bound(self.setup.within(f)).await
    }

    fn check(&self) -> Result<()> {
        if self.vault.is_chat_session(self.session) {
            Ok(())
        } else {
            Err(Error::Locked)
        }
    }
}

/// Verpackt eine Anfrage des SDK, damit Aufrufer die Schachtelung nicht prüfen
/// müssen.
type Boxed<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Eigene Laufzeit für das, was das SDK bei der Anmeldung startet: Geräteschlüssel
/// und Sicherung einrichten. Diese Aufgabe hält das SDK selbst am Leben und
/// fragte sonst nach einer Sperre den Server weiter.
struct Setup(Option<tokio::runtime::Runtime>);

impl Setup {
    fn new() -> Result<Setup> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("chat-setup")
            .enable_all()
            .build();
        Ok(Setup(Some(rt.map_err(|_| Error::Connect)?)))
    }

    /// Führt `f` hier aus; nur neue Aufgaben laufen auf der eigenen Laufzeit.
    async fn within<T>(&self, f: impl Future<Output = T>) -> T {
        let mut f = std::pin::pin!(f);
        std::future::poll_fn(|cx| {
            let _in = self.0.as_ref().map(|rt| rt.enter());
            f.as_mut().poll(cx)
        })
        .await
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            // Wartet nicht; das ist in einer Aufgabe verboten.
            rt.shutdown_background();
        }
    }
}

/// So lange läuft eine wartende Anfrage nach einer Sperre höchstens weiter.
const LOCK_CHECK: Duration = Duration::from_millis(50);

/// Fragt vor jedem Schritt von `f`, ob es weitergehen darf. Ein Schritt nach
/// der Sperre findet deshalb nie statt, auch wenn die Antwort auf den vorigen
/// schon da ist.
async fn bound<T>(open: impl Fn() -> bool, f: impl Future<Output = T>) -> Result<T> {
    let mut f = std::pin::pin!(f);
    let mut tick = tokio::time::interval(LOCK_CHECK);
    std::future::poll_fn(|cx| {
        while tick.poll_tick(cx).is_ready() {}
        if !open() {
            return std::task::Poll::Ready(Err(Error::Locked));
        }
        f.as_mut().poll(cx).map(Ok)
    })
    .await
}

/// Fehler einer Anfrage ohne SDK.
fn transport(e: &reqwest::Error) -> Error {
    if is_certificate(e) {
        Error::Certificate
    } else {
        Error::Connect
    }
}

fn causes<'a>(
    e: &'a (dyn std::error::Error + 'static),
) -> impl Iterator<Item = &'a (dyn std::error::Error + 'static)> {
    std::iter::successors(Some(e), |e| e.source())
}

/// Scheiterte die Prüfung des Zertifikats? `rustls::Error` steckt je nach
/// Schicht in einem oder mehreren `io::Error`, die ihn in `source` auslassen.
fn is_certificate(e: &(dyn std::error::Error + 'static)) -> bool {
    causes(e).any(|e| {
        let mut e = e;
        while let Some(inner) = e
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
        {
            e = inner;
        }
        matches!(e.downcast_ref(), Some(rustls::Error::InvalidCertificate(_)))
    })
}

/// Kam keine Antwort des Servers zustande?
fn is_network(e: &(dyn std::error::Error + 'static)) -> bool {
    causes(e).any(|e| e.is::<reqwest::Error>())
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

    /// Erst wartet die Anfrage auf das Netz, dann schickt sie den nächsten
    /// Schritt. Nach der Sperre darf es dazu nicht mehr kommen.
    #[tokio::test]
    async fn sperre_haelt_den_naechsten_schritt_auf() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        for answer in [true, false] {
            let (open, sent) = (AtomicBool::new(true), AtomicUsize::new(0));
            let net = tokio::sync::Notify::new();
            let steps = async {
                sent.fetch_add(1, SeqCst);
                net.notified().await;
                sent.fetch_add(1, SeqCst);
            };
            let lock = async {
                tokio::task::yield_now().await;
                open.store(false, SeqCst);
                if answer {
                    net.notify_one();
                }
            };
            let (r, ()) = tokio::join!(bound(|| open.load(SeqCst), steps), lock);
            assert!(matches!(r, Err(Error::Locked)));
            assert_eq!(sent.load(SeqCst), 1);
        }
        assert_eq!(bound(|| true, async { 7 }).await.unwrap(), 7);
    }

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
