//! Dauerhafte Verbindung zum Homeserver: entsperrt als Abgleich, gesperrt nur
//! als Prüfung der Sitzung.
//!
//! Gesperrt (Entscheidung des Inhabers) gibt es keinen Speicher. Die App fragt
//! dann nur nach, ob der Homeserver die Sitzung kennt (`whoami`) und, wenn
//! gewünscht, wann er zuletzt eine Mitteilung vorgemerkt hat
//! (`notifications`). Aus dieser Antwort liest sie nur Zeit und Gelesen-Marke;
//! den Rest verwirft sie. Sie ruft keine Nachrichtenschlüssel ab und bestätigt
//! keinen Stand; der Server hält alles bis zum Entsperren bereit.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use matrix_sdk::config::SyncSettings;
use matrix_sdk::ruma::api::client::filter::FilterDefinition;
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::send_queue::SendQueueRoomError;
use matrix_sdk::sliding_sync::VersionBuilder;
use matrix_sdk::{Client, SessionChange};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast, watch};
use tokio::time::Instant;
use url::Url;
use zeroize::Zeroizing;

use crate::{Chat, Error, Net, Result, Session, Tokens, http};

/// Wartezeit des Servers je Abgleich, wenn nichts Neues vorliegt.
const POLL: Duration = Duration::from_secs(30);
/// Prüftakt im gesperrten Zustand.
pub const LOCKED_TICK: Duration = Duration::from_secs(60);
/// Pausen nach Fehlern; die letzte gilt weiter.
const BACKOFF: [u64; 5] = [2, 5, 10, 30, 60];
/// Mindestabstand zweier Abgleiche, falls der Server nicht wartet.
const GAP: Duration = Duration::from_millis(250);

/// Stand der Verbindung für die Anzeige.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "reason", rename_all = "camelCase")]
pub enum Status {
    /// Wird verbunden, auch nach einer Unterbrechung.
    #[default]
    Connecting,
    Online,
    /// Eingreifen nötig.
    Failed(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// Zertifikat ungültig oder nicht vertrauenswürdig.
    Certificate,
    /// Der Server kennt die Sitzung nicht mehr.
    SignedOut,
    /// Der Chat soll über den Relay laufen, und der ist nicht nutzbar.
    Relay,
    /// Speicher oder Verbindung ließen sich nicht einrichten.
    Start,
}

/// Warum die Verbindung endete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Der Tresor ist gesperrt oder der Aufrufer hat beendet.
    Stopped,
    /// Der Server kennt die Sitzung nicht mehr. `keep`: Das Gerät bleibt ihm
    /// bekannt; eine neue Anmeldung führt es fort.
    SignedOut { keep: bool },
}

/// Richtet etwas ein, das nur örtlich scheitern kann, z. B. den Speicher bei
/// voller Platte. Nach einem Fehler steht der Grund im Status, bis `retry` es
/// erneut versucht. `None`: Der Tresor ist gesperrt.
pub async fn prepare<T, F: Future<Output = Result<T>>>(
    retry: &Notify,
    on: impl Fn(Status),
    mut f: impl FnMut() -> F,
) -> Option<T> {
    loop {
        match f().await {
            Ok(t) => return Some(t),
            Err(Error::Locked) => return None,
            Err(_) => on(Status::Failed(Reason::Start)),
        }
        retry.notified().await;
        on(Status::Connecting);
    }
}

fn pause(failures: usize) -> Duration {
    let i = failures.saturating_sub(1).min(BACKOFF.len() - 1);
    Duration::from_secs(BACKOFF[i])
}

/// Der Server hat geantwortet.
struct Online<'a> {
    chat: &'a Chat,
    client: &'a Client,
    on: &'a (dyn Fn(Status) + Sync),
    /// Fehler in Folge.
    failures: AtomicUsize,
    /// Nicht gesendete Nachrichten erneut senden.
    resend: AtomicBool,
    unsent: Mutex<broadcast::Receiver<SendQueueRoomError>>,
}

impl Online<'_> {
    /// Fehler, wenn der Tresor inzwischen sperrt: Das SDK übergeht manche
    /// Fehler des Speichers und gliche sonst weiter ab.
    async fn reached(&self) -> matrix_sdk::Result<()> {
        if self.chat.check().is_err() {
            return Err(ended());
        }
        self.failures.store(0, Ordering::Relaxed);
        (self.on)(Status::Online);
        {
            let mut unsent = self.unsent.lock().unwrap_or_else(|e| e.into_inner());
            while let Ok(e) = unsent.try_recv() {
                self.resend.fetch_or(e.is_recoverable, Ordering::Relaxed);
            }
        }
        // Nach einer Störung hält das SDK die Warteschlange an.
        if self.resend.swap(false, Ordering::Relaxed) {
            self.client.send_queue().set_enabled(true).await;
        }
        Ok(())
    }
}

fn ended() -> matrix_sdk::Error {
    matrix_sdk::Error::UnknownError("Abgleich beendet".into())
}

/// Hält den entsperrten Chat verbunden, bis der Tresor sperrt oder die Sitzung
/// endet. `retry` beendet eine Wartezeit sofort.
pub async fn run(chat: &Chat, retry: &Notify, on: impl Fn(Status) + Sync) -> End {
    let Ok(client) = chat.client() else {
        return End::Stopped;
    };
    let mut changes = client.subscribe_to_session_changes();
    let online = Online {
        chat,
        client,
        on: &on,
        failures: AtomicUsize::new(0),
        resend: AtomicBool::new(true),
        unsent: Mutex::new(client.send_queue().subscribe_errors()),
    };
    on(Status::Connecting);
    loop {
        let sync: crate::Boxed<'_, _> = Box::pin(sync(chat, client, &online));
        let e = sync.await;
        if chat.check().is_err() {
            return End::Stopped;
        }
        if let Some(keep) = signed_out(&e, &mut changes) {
            on(Status::Failed(Reason::SignedOut));
            return End::SignedOut { keep };
        }
        // Der Server hat den Stand des Abgleichs verworfen: sofort neu.
        if matches!(e.client_api_error_kind(), Some(ErrorKind::UnknownPos))
            && online.failures.fetch_add(1, Ordering::Relaxed) == 0
        {
            continue;
        }
        let n = online.failures.fetch_add(1, Ordering::Relaxed) + 1;
        online.resend.store(true, Ordering::Relaxed);
        on(if crate::is_certificate(&e) {
            Status::Failed(Reason::Certificate)
        } else {
            Status::Connecting
        });
        tokio::select! {
            _ = tokio::time::sleep(pause(n)) => {}
            _ = retry.notified() => {}
        }
    }
}

/// Gleicht ab, bis ein Fehler auftritt. Mit Sliding Sync kommen zuerst die
/// neuesten Räume; ältere Server bekommen den klassischen Abgleich.
async fn sync(chat: &Chat, client: &Client, online: &Online<'_>) -> matrix_sdk::Error {
    // Fragt den Server nur, wenn nichts gespeichert ist.
    let known = match client.supported_versions().await {
        Ok(v) => v,
        Err(e) => return e.into(),
    };
    match VersionBuilder::Discover.build(Some(&known)) {
        Ok(v) => {
            client.set_sliding_sync_version(v);
            sliding(chat, client, online).await
        }
        Err(_) => classic(client, online).await,
    }
}

/// Raumliste und Schlüssel laufen getrennt, damit neue Nachrichten nicht auf
/// Schlüssel warten und umgekehrt. Beide enden mit diesem Future.
async fn sliding(chat: &Chat, client: &Client, online: &Online<'_>) -> matrix_sdk::Error {
    use matrix_sdk_ui::{encryption_sync_service as keys, room_list_service as rooms};
    let permit = Arc::new(tokio::sync::Mutex::new(
        keys::EncryptionSyncPermit::new_for_testing(),
    ));
    let rooms = match rooms::RoomListService::new(client.clone()).await {
        Ok(r) => r,
        Err(rooms::Error::SlidingSync(e)) => return e,
        Err(_) => return ended(),
    };
    let keys = match keys::EncryptionSyncService::new(client.clone(), None).await {
        Ok(k) => k,
        Err(
            keys::Error::SlidingSync(e) | keys::Error::LockError(e) | keys::Error::ClientError(e),
        ) => {
            return e;
        }
    };
    let mut focus = chat.focus.subscribe();
    focus.mark_changed();
    let mut list = std::pin::pin!(rooms.sync());
    let mut key_sync = Box::pin(keys.sync(permit.clone().lock_owned().await));
    loop {
        tokio::select! {
            Ok(()) = focus.changed() => {
                let id = focus.borrow_and_update().clone();
                if let Some(id) = id {
                    rooms.set_room_subscriptions(&[&id]).await;
                }
            }
            r = list.next() => match r {
                Some(Ok(())) => {
                    if let Err(e) = online.reached().await {
                        return e;
                    }
                    if chat.comparing.load(Ordering::Relaxed) > 0 {
                        // Antworten auf Schritte im Raum schickt das SDK nur zu
                        // Beginn einer Schlüsselanfrage; die läuft sonst noch
                        // bis zu 30 Sekunden.
                        drop(key_sync);
                        key_sync = Box::pin(keys.sync(permit.clone().lock_owned().await));
                    }
                }
                Some(Err(rooms::Error::SlidingSync(e))) => return e,
                _ => return ended(),
            },
            r = key_sync.next() => match r {
                Some(Ok(())) => {}
                Some(Err(
                    keys::Error::SlidingSync(e)
                    | keys::Error::LockError(e)
                    | keys::Error::ClientError(e),
                )) => return e,
                None => return ended(),
            },
        }
    }
}

async fn classic(client: &Client, online: &Online<'_>) -> matrix_sdk::Error {
    let filter = FilterDefinition::with_lazy_loading();
    // Der erste Abgleich wartet nicht, damit der Status sofort stimmt.
    let mut wait = Duration::ZERO;
    loop {
        let started = Instant::now();
        let settings = SyncSettings::new()
            .filter(filter.clone().into())
            .timeout(wait);
        if let Err(e) = client.sync_once(settings).await {
            return e;
        }
        if let Err(e) = online.reached().await {
            return e;
        }
        wait = POLL;
        tokio::time::sleep_until(started + GAP).await;
    }
}

/// Hat der Server die Sitzung beendet? Der Wert sagt, ob er das Gerät behält.
fn signed_out(
    e: &matrix_sdk::Error,
    changes: &mut broadcast::Receiver<SessionChange>,
) -> Option<bool> {
    if let Some(ErrorKind::UnknownToken(d)) = e.client_api_error_kind() {
        return Some(d.soft_logout);
    }
    // Abgelehnte Erneuerung des Tokens.
    loop {
        match changes.try_recv() {
            Ok(SessionChange::UnknownToken(d)) => return Some(d.soft_logout),
            Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return None,
        }
    }
}

/// Zugriff auf die Token im Schlüsselbund, während der Tresor gesperrt ist.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Option<Tokens>;
    fn save(&self, t: &Tokens) -> bool;
}

/// Hält die Verbindung im gesperrten Zustand. Ein laufendes Erneuern der Token
/// wird auch bei `stop` zu Ende geführt, sonst ginge die Sitzung verloren.
/// `news` erfährt nur, dass seit Beginn etwas Neues da ist; ohne `news` fragt
/// die App nicht danach.
pub async fn run_locked(
    s: &Session,
    net: impl Into<Net>,
    store: &dyn TokenStore,
    mut stop: watch::Receiver<bool>,
    on: impl Fn(Status),
    tick: Duration,
    news: Option<&(dyn Fn() + Sync)>,
) -> Result<End> {
    let c = http::client(net.into(), 0)?;
    let mut tokens = s.tokens.clone();
    let mut failures = 0;
    // Zeit der neuesten Mitteilung; `None`: noch nicht gefragt.
    let mut newest: Option<u64> = None;
    on(Status::Connecting);
    loop {
        let r = tokio::select! {
            biased;
            _ = stop.wait_for(|s| *s) => return Ok(End::Stopped),
            r = whoami(&c, s, &tokens) => r,
        };
        let r = match r {
            // Vielleicht hat die entsperrte Verbindung das Token eben erneuert.
            Ok(Answer::Unknown) => match store.load().filter(|t| *t != tokens) {
                Some(t) => {
                    tokens = t;
                    continue;
                }
                None => match refresh(&c, s, &tokens).await {
                    Ok(Some(t)) => {
                        store.save(&t);
                        tokens = t;
                        continue;
                    }
                    Ok(None) => Ok(Answer::Unknown),
                    Err(e) => Err(e),
                },
            },
            r => r,
        };
        let wait = match r {
            Ok(Answer::Ours) => {
                failures = 0;
                on(Status::Online);
                if let Some(news) = news {
                    let r = tokio::select! {
                        biased;
                        _ = stop.wait_for(|s| *s) => return Ok(End::Stopped),
                        r = latest_unread(&c, s, &tokens) => r,
                    };
                    // Fehlt die Funktion oder scheitert die Anfrage, bleibt es
                    // beim Status.
                    if let Ok(Some(at)) = r {
                        if newest.is_some_and(|n| at > n) {
                            news();
                        }
                        newest = Some(newest.unwrap_or(0).max(at));
                    }
                }
                tick
            }
            Ok(Answer::Unknown) => {
                on(Status::Failed(Reason::SignedOut));
                return Ok(End::SignedOut { keep: true });
            }
            Err(e) => {
                failures += 1;
                on(if matches!(e, Error::Certificate) {
                    Status::Failed(Reason::Certificate)
                } else {
                    Status::Connecting
                });
                pause(failures)
            }
        };
        tokio::select! {
            _ = stop.wait_for(|s| *s) => return Ok(End::Stopped),
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

enum Answer {
    Ours,
    Unknown,
}

async fn whoami(c: &reqwest::Client, s: &Session, t: &Tokens) -> Result<Answer> {
    #[derive(Deserialize)]
    struct Who {
        user_id: String,
        device_id: Option<String>,
    }
    let url = http::endpoint(&s.homeserver, "/_matrix/client/v3/account/whoami")?;
    let (status, body) = http::send(c.get(url).bearer_auth(t.access.as_str())).await?;
    match status {
        200 => {
            let w: Who = serde_json::from_slice(&body).map_err(|_| Error::Connect)?;
            let ours = w.user_id == s.user_id && w.device_id.is_none_or(|d| d == s.device_id);
            Ok(if ours { Answer::Ours } else { Answer::Unknown })
        }
        401 => Ok(Answer::Unknown),
        _ => Err(Error::Connect),
    }
}

/// Zeit der neuesten ungelesenen Mitteilung, 0 ohne eine. `None`: Der Server
/// kann das nicht beantworten.
async fn latest_unread(c: &reqwest::Client, s: &Session, t: &Tokens) -> Result<Option<u64>> {
    #[derive(Deserialize)]
    struct List {
        notifications: Vec<One>,
    }
    // Raum, Absender und Inhalt stehen auch in der Antwort. Sie werden nicht
    // gelesen.
    #[derive(Deserialize)]
    struct One {
        read: bool,
        ts: u64,
    }
    let mut url = http::endpoint(&s.homeserver, "/_matrix/client/v3/notifications")?;
    url.query_pairs_mut().append_pair("limit", "3");
    let (status, body) = http::send(c.get(url).bearer_auth(t.access.as_str())).await?;
    if status != 200 {
        return Ok(None);
    }
    let l: List = serde_json::from_slice(&body).map_err(|_| Error::Connect)?;
    let times = l.notifications.iter().filter(|n| !n.read).map(|n| n.ts);
    Ok(Some(times.max().unwrap_or(0)))
}

/// Erneuert die Token (OAuth 2.0). `None`: abgelehnt oder nicht vorgesehen.
async fn refresh(c: &reqwest::Client, s: &Session, t: &Tokens) -> Result<Option<Tokens>> {
    #[derive(Deserialize)]
    struct New {
        access_token: Zeroizing<String>,
        refresh_token: Option<Zeroizing<String>>,
    }
    #[derive(Deserialize)]
    struct Refused {
        error: String,
    }
    let (Some(id), Some(old)) = (&s.client_id, &t.refresh) else {
        return Ok(None);
    };
    let endpoint: Url = crate::login::auth_metadata(c, &s.homeserver)
        .await?
        .ok_or(Error::Connect)?
        .token_endpoint;
    let form = Zeroizing::new(
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "refresh_token")
            .append_pair("refresh_token", old)
            .append_pair("client_id", id)
            .finish(),
    );
    let r = c
        .post(endpoint)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(form.as_bytes().to_vec());
    let (status, body) = http::send(r).await?;
    match status {
        200 => {
            let n: New = serde_json::from_slice(&body).map_err(|_| Error::Connect)?;
            Ok(Some(Tokens {
                access: n.access_token,
                refresh: n.refresh_token.or_else(|| Some(old.clone())),
            }))
        }
        400 | 401 => match serde_json::from_slice::<Refused>(&body) {
            Ok(r) if r.error == "invalid_grant" || r.error == "invalid_client" => Ok(None),
            _ => Err(Error::Connect),
        },
        _ => Err(Error::Connect),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pausen_wachsen_bis_zur_grenze() {
        assert_eq!(pause(1).as_secs(), 2);
        assert_eq!(pause(3).as_secs(), 10);
        assert_eq!(pause(500).as_secs(), 60);
    }

    #[tokio::test]
    async fn gescheiterter_start_ist_sichtbar_und_wiederholbar() {
        let (retry, seen) = (Notify::new(), std::sync::Mutex::new(Vec::new()));
        let left = std::cell::Cell::new(2);
        let on = |s| {
            seen.lock().unwrap().push(s);
            if s != Status::Connecting {
                retry.notify_one();
            }
        };
        let r = prepare(&retry, on, || async {
            left.set(left.get() - 1);
            if left.get() > 0 {
                Err(Error::Store)
            } else {
                Ok(7)
            }
        });
        assert_eq!(r.await, Some(7));
        let want = [Status::Failed(Reason::Start), Status::Connecting];
        assert_eq!(*seen.lock().unwrap(), want);
        let locked = prepare(
            &retry,
            |_| panic!(),
            || async { Err::<(), _>(Error::Locked) },
        );
        assert_eq!(locked.await, None);
    }

    #[test]
    fn status_fuer_die_oberflaeche() {
        let j = |s: Status| serde_json::to_string(&s).unwrap();
        assert_eq!(j(Status::Online), r#"{"state":"online"}"#);
        assert_eq!(
            j(Status::Failed(Reason::SignedOut)),
            r#"{"state":"failed","reason":"signedOut"}"#
        );
    }
}
