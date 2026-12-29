//! Dauerhafte Verbindung zum Homeserver: entsperrt als Abgleich, gesperrt nur
//! als Prüfung der Sitzung.
//!
//! Gesperrt (Entscheidung des Inhabers) gibt es keinen Speicher. Die App fragt
//! dann nur nach, ob der Homeserver die Sitzung kennt (`whoami`). Sie ruft
//! keine Nachrichten und keine Nachrichtenschlüssel ab und bestätigt keinen
//! Stand; der Server hält alles bis zum Entsperren bereit.

use std::time::Duration;

use matrix_sdk::SessionChange;
use matrix_sdk::config::SyncSettings;
use matrix_sdk::ruma::api::client::filter::FilterDefinition;
use matrix_sdk::ruma::api::error::ErrorKind;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast, watch};
use tokio::time::Instant;
use url::Url;
use zeroize::Zeroizing;

use crate::{Chat, Error, Result, Session, Tokens, http};

/// Wartezeit des Servers je Abgleich, wenn nichts Neues vorliegt.
const POLL: Duration = Duration::from_secs(30);
/// Prüftakt im gesperrten Zustand.
const LOCKED_TICK: Duration = Duration::from_secs(60);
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

fn pause(failures: usize) -> Duration {
    let i = failures.saturating_sub(1).min(BACKOFF.len() - 1);
    Duration::from_secs(BACKOFF[i])
}

/// Hält den entsperrten Chat verbunden, bis der Tresor sperrt oder die Sitzung
/// endet. `retry` beendet eine Wartezeit sofort.
pub async fn run(chat: &Chat, retry: &Notify, on: impl Fn(Status)) -> End {
    let Ok(client) = chat.client() else {
        return End::Stopped;
    };
    let mut changes = client.subscribe_to_session_changes();
    let filter = FilterDefinition::with_lazy_loading();
    let mut failures = 0;
    // Der erste Abgleich wartet nicht, damit der Status sofort stimmt.
    let mut wait = Duration::ZERO;
    on(Status::Connecting);
    loop {
        let started = Instant::now();
        let settings = SyncSettings::new()
            .filter(filter.clone().into())
            .timeout(wait);
        let sync: crate::Boxed<'_, _> = Box::pin(client.sync_once(settings));
        let r = sync.await;
        if chat.check().is_err() {
            return End::Stopped;
        }
        let e = match r {
            Ok(_) => {
                on(Status::Online);
                (failures, wait) = (0, POLL);
                tokio::time::sleep_until(started + GAP).await;
                continue;
            }
            Err(e) => e,
        };
        if let Some(keep) = signed_out(&e, &mut changes) {
            on(Status::Failed(Reason::SignedOut));
            return End::SignedOut { keep };
        }
        failures += 1;
        wait = Duration::ZERO;
        on(if crate::is_certificate(&e) {
            Status::Failed(Reason::Certificate)
        } else {
            Status::Connecting
        });
        tokio::select! {
            _ = tokio::time::sleep(pause(failures)) => {}
            _ = retry.notified() => {}
        }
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
pub async fn run_locked(
    s: &Session,
    tls: rustls::ClientConfig,
    store: &dyn TokenStore,
    mut stop: watch::Receiver<bool>,
    on: impl Fn(Status),
) -> Result<End> {
    let c = http::client(tls, 0)?;
    let mut tokens = s.tokens.clone();
    let mut failures = 0;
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
                LOCKED_TICK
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
