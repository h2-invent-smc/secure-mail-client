//! Vertrauen: eigenes Gerät bestätigen, Schlüssel sichern und
//! wiederherstellen, Personen bestätigen (#215, Schritt 4).
//!
//! Ein Gerät ist bestätigt, wenn die Identität seines Besitzers es
//! unterschrieben hat. Das geschieht im Vergleich mit einem anderen Gerät oder
//! mit dem Wiederherstellungsschlüssel. Nur bestätigte Geräte erhalten und
//! verschicken Nachrichtenschlüssel.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures_util::{Stream, StreamExt, stream_select};
use matrix_sdk::encryption::backups::BackupState;
use matrix_sdk::encryption::identities::UserIdentity;
pub use matrix_sdk::encryption::recovery::IdentityResetHandle;
use matrix_sdk::encryption::recovery::{RecoveryError, RecoveryState};
use matrix_sdk::encryption::secret_storage::SecretStorageError;
use matrix_sdk::encryption::verification::{
    CancelInfo, SasState, SasVerification, Verification, VerificationRequest,
    VerificationRequestState,
};
use matrix_sdk::encryption::{CrossSigningResetAuthType, VerificationState};
use matrix_sdk::ruma::api::client::uiaa::{AuthFlow, AuthType, UserIdentifier};
use matrix_sdk::ruma::events::key::verification::VerificationMethod;
use matrix_sdk::ruma::events::key::verification::cancel::CancelCode;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::room::message::{MessageType, OriginalSyncRoomMessageEvent};
use matrix_sdk::ruma::{DeviceId, OwnedUserId, UserId};
use matrix_sdk_base::crypto::{DeviceData, IdentityState, UserIdentityData};
use serde::Serialize;
use tokio::sync::mpsc;
use url::Url;
use zeroize::Zeroizing;

use crate::timeline::Person;
use crate::{Chat, Error, Result, rooms, text};

/// Wer angefragt wurde, überlässt dem anderen so lange den nächsten Schritt.
const YIELD: Duration = Duration::from_secs(3);
/// So oft und in diesem Abstand fragt die App nach der Unterschrift.
const PROOFS: usize = 20;
const PROOF: Duration = Duration::from_millis(500);

/// Ist dieses Gerät bestätigt?
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Device {
    /// Noch nicht bekannt, z. B. vor dem ersten Abgleich.
    #[default]
    Unknown,
    Confirmed,
    Unconfirmed,
}

/// Wiederherstellung mit Schlüssel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Recovery {
    #[default]
    Unknown,
    /// Nicht eingerichtet.
    Off,
    /// Eingerichtet, und dieses Gerät kennt alle Schlüssel.
    On,
    /// Eingerichtet, aber auf diesem Gerät fehlen Schlüssel.
    Incomplete,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trust {
    pub device: Device,
    pub recovery: Recovery,
    /// Die App sichert Nachrichtenschlüssel verschlüsselt auf dem Server.
    pub backup: bool,
    /// Es gibt ein anderes bestätigtes Gerät zum Vergleichen.
    pub others: bool,
}

/// Meldet den Stand jetzt und nach jeder Änderung, bis der Tresor sperrt.
pub async fn watch(chat: &Chat, on: impl Fn(Trust)) {
    let Ok(client) = chat.client() else { return };
    let e = client.encryption();
    let backups = e.backups();
    let mut changes = std::pin::pin!(stream_select!(
        Box::pin(e.verification_state().map(|_| ())) as Changes,
        Box::pin(e.recovery().state_stream().map(|_| ())) as Changes,
        Box::pin(backups.state_stream().map(|_| ())) as Changes,
    ));
    let mut last = None;
    while changes.next().await.is_some() {
        let Ok(t) = trust(chat).await else { return };
        if last != Some(t) {
            last = Some(t);
            on(t);
        }
    }
}

type Changes = std::pin::Pin<Box<dyn Stream<Item = ()> + Send>>;

pub async fn trust(chat: &Chat) -> Result<Trust> {
    let e = chat.client()?.encryption();
    let others = e.has_devices_to_verify_against().await.unwrap_or(false);
    chat.check()?;
    Ok(Trust {
        device: match e.verification_state().get() {
            VerificationState::Unknown => Device::Unknown,
            VerificationState::Verified => Device::Confirmed,
            VerificationState::Unverified => Device::Unconfirmed,
        },
        recovery: match e.recovery().state() {
            RecoveryState::Unknown => Recovery::Unknown,
            RecoveryState::Enabled => Recovery::On,
            RecoveryState::Disabled => Recovery::Off,
            RecoveryState::Incomplete => Recovery::Incomplete,
        },
        backup: matches!(
            e.backups().state(),
            BackupState::Enabled | BackupState::Downloading
        ),
        others,
    })
}

/// Ein Gerät des eigenen Kontos.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnDevice {
    pub id: String,
    pub name: Option<String>,
    pub this: bool,
    pub confirmed: bool,
    /// Zuletzt benutzt, wenn der Server das angibt (Millisekunden).
    pub seen: Option<u64>,
}

/// Alle Geräte des Kontos, dieses zuerst.
pub async fn devices(chat: &Chat) -> Result<Vec<OwnDevice>> {
    let client = chat.client()?;
    let (Some(me), Some(this)) = (client.user_id(), client.device_id()) else {
        return Err(Error::Locked);
    };
    let known = client.encryption().get_user_devices(me).await;
    let known = known.map_err(|_| Error::Store)?;
    let list = client.devices().await.map_err(|_| Error::Connect)?.devices;
    chat.check()?;
    let mut out: Vec<OwnDevice> = list
        .into_iter()
        .map(|d| OwnDevice {
            confirmed: known
                .get(&d.device_id)
                .is_some_and(|k| k.is_cross_signed_by_owner()),
            this: d.device_id == this,
            name: d.display_name.map(|n| text::name(&n)),
            seen: d.last_seen_ts.map(|t| t.0.into()),
            id: d.device_id.to_string(),
        })
        .collect();
    out.sort_by_key(|d| (!d.this, std::cmp::Reverse(d.seen)));
    Ok(out)
}

// ------------------------------------------------------- Wiederherstellung

/// Richtet Sicherung und Wiederherstellung ein. Liefert den Schlüssel; die App
/// zeigt ihn einmal und speichert ihn nicht.
pub async fn set_up_recovery(chat: &Chat) -> Result<Zeroizing<String>> {
    confirmed(chat).await?;
    let r = chat.client()?.encryption().recovery();
    let enable: crate::Boxed<'_, _> = Box::pin(r.enable().into_future());
    let key = chat.bound(enable).await?.map_err(recovery_error)?;
    let key = Zeroizing::new(key);
    chat.check()?;
    Ok(key)
}

/// Ersetzt den Schlüssel; der bisherige gilt danach nicht mehr.
pub async fn new_recovery_key(chat: &Chat) -> Result<Zeroizing<String>> {
    confirmed(chat).await?;
    let r = chat.client()?.encryption().recovery();
    let reset: crate::Boxed<'_, _> = Box::pin(r.reset_key().into_future());
    let key = Zeroizing::new(chat.bound(reset).await?.map_err(recovery_error)?);
    chat.check()?;
    Ok(key)
}

/// Bestätigt dieses Gerät mit dem Wiederherstellungsschlüssel und holt die
/// gesicherten Nachrichtenschlüssel.
pub async fn recover(chat: &Chat, key: &str) -> Result<()> {
    let r = chat.client()?.encryption().recovery();
    let recover: crate::Boxed<'_, _> = Box::pin(r.recover_and_fix_backup(key.trim()));
    chat.bound(recover).await?.map_err(recovery_error)?;
    chat.check()
}

async fn confirmed(chat: &Chat) -> Result<()> {
    match trust(chat).await?.device {
        Device::Confirmed => Ok(()),
        _ => Err(Error::Unconfirmed),
    }
}

fn recovery_error(e: RecoveryError) -> Error {
    match e {
        RecoveryError::BackupExistsOnServer => Error::OtherBackup,
        RecoveryError::SecretStorage(SecretStorageError::SecretStorageKey(_)) => Error::BadKey,
        RecoveryError::SecretStorage(SecretStorageError::MissingKeyInfo { .. }) => Error::NoKey,
        _ => Error::Connect,
    }
}

/// Neue Identität, wenn weder ein anderes Gerät noch der Schlüssel da ist.
pub enum Reset {
    Done,
    /// Der Server verlangt das Passwort des Kontos.
    Password(Box<IdentityResetHandle>),
    /// Zustimmung auf dieser Seite des Anbieters; danach [`finish_reset`].
    Browser(Url, Box<IdentityResetHandle>),
}

pub async fn reset(chat: &Chat) -> Result<Reset> {
    let r = chat.client()?.encryption().recovery();
    let reset: crate::Boxed<'_, _> = Box::pin(r.reset_identity());
    let handle = chat.bound(reset).await?.map_err(recovery_error)?;
    chat.check()?;
    let Some(h) = handle.map(Box::new) else {
        return Ok(Reset::Done);
    };
    Ok(match h.auth_type() {
        CrossSigningResetAuthType::Uiaa(i) => {
            let password = |f: &AuthFlow| f.stages == [AuthType::Password];
            if !i.auth_info().flows.iter().any(password) {
                return Err(Error::NoReset);
            }
            Reset::Password(h)
        }
        CrossSigningResetAuthType::OAuth(o) => {
            let url = o.approval_url.clone();
            if url.scheme() != "https" {
                return Err(Error::Browser);
            }
            Reset::Browser(url, h)
        }
    })
}

/// Schließt [`reset`] ab. Mit Browser wartet das auf die Zustimmung dort.
pub async fn finish_reset(
    chat: &Chat,
    handle: &IdentityResetHandle,
    password: Option<&str>,
) -> Result<()> {
    let auth = match handle.auth_type() {
        CrossSigningResetAuthType::Uiaa(info) => {
            let me = chat.client()?.user_id().ok_or(Error::Locked)?;
            info.as_password_auth_data(
                UserIdentifier::Matrix(me.to_owned().into()),
                password.ok_or(Error::BadLogin)?.to_owned(),
            )
        }
        CrossSigningResetAuthType::OAuth(info) => info.as_auth_data(),
    };
    let reset: crate::Boxed<'_, _> = Box::pin(handle.reset(auth));
    match chat.bound(reset).await? {
        Ok(()) => chat.check(),
        Err(RecoveryError::Sdk(e)) if e.as_uiaa_response().is_some() => Err(Error::BadLogin),
        Err(e) => Err(recovery_error(e)),
    }
}

// ------------------------------------------------------------- Vergleichen

/// Stand eines Vergleichs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "stage", content = "with", rename_all = "camelCase")]
pub enum Stage {
    /// Die andere Seite hat angefragt.
    Asked,
    /// Warten auf die andere Seite.
    Waiting,
    /// Sieben Symbole mit Namen; beide Seiten müssen dieselben sehen.
    Compare(Vec<(String, String)>),
    /// Hier bestätigt, die andere Seite noch nicht.
    Matched,
    Done,
    Cancelled(Cancelled),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Cancelled {
    /// Hier abgebrochen.
    Here,
    There,
    Timeout,
    /// Eine Seite hat andere Symbole gesehen.
    Mismatch,
    /// Auf einem anderen Gerät angenommen.
    Elsewhere,
    /// Die Symbole passten, aber die Unterschrift fehlt. Nichts ist bestätigt.
    Unproven,
    Other,
}

fn cancelled(c: &CancelInfo) -> Stage {
    Stage::Cancelled(match c.cancel_code() {
        CancelCode::MismatchedSas | CancelCode::MismatchedCommitment | CancelCode::KeyMismatch => {
            Cancelled::Mismatch
        }
        CancelCode::Timeout => Cancelled::Timeout,
        CancelCode::Accepted => Cancelled::Elsewhere,
        _ if c.cancelled_by_us() => Cancelled::Here,
        CancelCode::User => Cancelled::There,
        _ => Cancelled::Other,
    })
}

/// Ein laufender Vergleich mit einem eigenen Gerät oder einer Person.
pub struct Compare {
    request: VerificationRequest,
    sas: Mutex<Option<SasVerification>>,
    /// Mit wem; beim eigenen Konto die eigene Adresse.
    pub who: Person,
    /// Eigenes Gerät statt einer anderen Person.
    pub own: bool,
    /// Die andere Seite hat angefragt.
    pub incoming: bool,
}

/// Mit wem verglichen wird.
pub enum With<'a> {
    /// Den eigenen anderen Geräten.
    Own,
    Person(&'a str),
}

/// Hat der Vergleich das erwartete Ziel geprüft? Beim eigenen Konto ist das
/// das andere Gerät, sonst die Identität der Person.
fn covered<'a>(
    own: bool,
    (user, device): (&UserId, &DeviceId),
    mut devices: impl Iterator<Item = (&'a UserId, &'a DeviceId)>,
    mut identities: impl Iterator<Item = &'a UserId>,
) -> bool {
    if own {
        devices.any(|d| d == (user, device))
    } else {
        identities.any(|i| i == user)
    }
}

/// Fragt, bis der Nachweis da ist, höchstens [`PROOFS`] mal.
async fn proven<'a>(pause: Duration, mut ask: impl FnMut() -> crate::Boxed<'a, bool>) -> bool {
    for n in 0..PROOFS {
        if n > 0 {
            tokio::time::sleep(pause).await;
        }
        if ask().await {
            return true;
        }
    }
    false
}

impl Compare {
    /// Liegt die Unterschrift auf dem Server? Vorher ist niemand bestätigt.
    async fn signed(&self, chat: &Chat, device: &DeviceId) -> bool {
        let Ok(client) = chat.client() else {
            return false;
        };
        let id = self.request.other_user_id();
        let e = client.encryption();
        // Holt auch die Geräte neu.
        let ask: crate::Boxed<'_, _> = Box::pin(e.request_user_identity(id));
        let Ok(Some(i)) = ask.await else { return false };
        if !self.own {
            return i.is_verified();
        }
        // Beide Seiten brauchen die Unterschrift des Kontos.
        let Some(this) = client.device_id() else {
            return false;
        };
        let l = e.get_user_devices(id).await;
        l.is_ok_and(|l| {
            [this, device]
                .iter()
                .all(|d| l.get(d).is_some_and(|d| d.is_cross_signed_by_owner()))
        })
    }

    async fn ended(
        &self,
        chat: &Chat,
        device: &DeviceId,
        devices: &[DeviceData],
        identities: &[UserIdentityData],
    ) -> Stage {
        let target = (self.request.other_user_id(), device);
        let devices = devices.iter().map(|d| (d.user_id(), d.device_id()));
        let identities = identities.iter().map(|i| i.user_id());
        let ask = || Box::pin(self.signed(chat, device)) as crate::Boxed<'_, bool>;
        if covered(self.own, target, devices, identities) && proven(PROOF, ask).await {
            Stage::Done
        } else {
            Stage::Cancelled(Cancelled::Unproven)
        }
    }
}

/// Solange ein Vergleich über einen Raum läuft, schickt der Abgleich Antworten
/// ohne Verzögerung.
struct Active<'a>(&'a Chat);

impl Active<'_> {
    fn new(chat: &Chat) -> Active<'_> {
        chat.comparing.fetch_add(1, Ordering::Relaxed);
        Active(chat)
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.comparing.fetch_sub(1, Ordering::Relaxed);
    }
}

fn methods() -> Vec<VerificationMethod> {
    vec![VerificationMethod::SasV1]
}

impl Compare {
    async fn new(chat: &Chat, request: VerificationRequest) -> Result<Compare> {
        let id = request.other_user_id().to_owned();
        Ok(Compare {
            who: who(
                chat,
                &id,
                request.room_id().and_then(|r| chat.client.get_room(r)),
            )
            .await,
            own: request.is_self_verification(),
            incoming: !request.we_started(),
            sas: Mutex::default(),
            request,
        })
    }

    /// Fragt die andere Seite an.
    pub async fn ask(chat: &Chat, with: With<'_>) -> Result<Compare> {
        let client = chat.client()?;
        let id = match with {
            With::Own => client.user_id().ok_or(Error::Locked)?.to_owned(),
            With::Person(p) => {
                // Ohne bestätigtes eigenes Gerät gälte das Ergebnis nur hier.
                confirmed(chat).await?;
                UserId::parse(p).map_err(|_| Error::BadAddress)?
            }
        };
        let identity = identity(chat, &id, true).await?.ok_or(Error::NoIdentity)?;
        let ask: crate::Boxed<'_, _> =
            Box::pin(identity.request_verification_with_methods(methods()));
        let request = chat.bound(ask).await?.map_err(|_| Error::Connect)?;
        chat.check()?;
        Compare::new(chat, request).await
    }

    pub async fn accept(&self, chat: &Chat) -> Result<()> {
        let accept = self.request.accept_with_methods(methods());
        chat.bound(accept).await?.map_err(|_| Error::Connect)
    }

    /// Sind die Symbole gleich? Nein bricht ab und warnt die andere Seite.
    pub async fn answer(&self, chat: &Chat, same: bool) -> Result<()> {
        let sas = self.sas.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let sas = sas.ok_or(Error::NoCompare)?;
        let answer = async {
            if same {
                sas.confirm().await
            } else {
                sas.mismatch().await
            }
        };
        chat.bound(answer).await?.map_err(|_| Error::Connect)
    }

    pub async fn cancel(&self, chat: &Chat) {
        let sas = self.sas.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let cancel = async {
            match sas {
                Some(s) => s.cancel().await,
                None => self.request.cancel().await,
            }
        };
        let _ = chat.bound(cancel).await;
    }

    /// Führt den Vergleich und meldet jeden Schritt, bis er endet.
    pub async fn follow(&self, chat: &Chat, on: impl Fn(Stage)) {
        // Gesperrt: Die Anzeige ist schon leer.
        let _ = chat.bound(self.steps(chat, on)).await;
    }

    async fn steps(&self, chat: &Chat, on: impl Fn(Stage)) {
        let _active = self.request.room_id().map(|_| Active::new(chat));
        let mut changes = std::pin::pin!(self.request.changes());
        let mut state = Some(self.request.state());
        let sas = loop {
            let Some(s) = state else { return };
            let mut wait = None;
            match s {
                VerificationRequestState::Requested { .. } => on(Stage::Asked),
                VerificationRequestState::Created { .. } => on(Stage::Waiting),
                VerificationRequestState::Ready { .. } => {
                    on(Stage::Waiting);
                    wait = Some(if self.incoming { YIELD } else { Duration::ZERO });
                }
                VerificationRequestState::Transitioned { verification } => {
                    if let Verification::SasV1(s) = verification {
                        break s;
                    }
                    return on(Stage::Cancelled(Cancelled::Other));
                }
                // Ohne Vergleich hier ist nichts nachgewiesen.
                VerificationRequestState::Done => {
                    return on(Stage::Cancelled(Cancelled::Unproven));
                }
                VerificationRequestState::Cancelled(c) => return on(cancelled(&c)),
            }
            state = match wait {
                Some(w) => match tokio::time::timeout(w, changes.next()).await {
                    Ok(s) => s,
                    Err(_) => match self.request.start_sas().await {
                        Ok(Some(s)) => break s,
                        _ => changes.next().await,
                    },
                },
                None => changes.next().await,
            };
        };
        *self.sas.lock().unwrap_or_else(|e| e.into_inner()) = Some(sas.clone());
        let mut changes = std::pin::pin!(sas.changes());
        let mut state = Some(sas.state());
        while let Some(s) = state {
            match s {
                SasState::Created { .. } | SasState::Accepted { .. } => on(Stage::Waiting),
                SasState::Started { .. } => {
                    on(Stage::Waiting);
                    if !sas.we_started() && sas.accept().await.is_err() {
                        self.cancel(chat).await;
                    }
                }
                SasState::KeysExchanged { emojis, .. } => match emojis {
                    Some(e) => on(Stage::Compare(
                        e.emojis
                            .iter()
                            .map(|e| (e.symbol.to_owned(), german(e.description).to_owned()))
                            .collect(),
                    )),
                    // Ohne Symbole gibt es nichts zu vergleichen.
                    None => self.cancel(chat).await,
                },
                SasState::Confirmed => on(Stage::Matched),
                SasState::Done {
                    verified_devices: d,
                    verified_identities: i,
                } => {
                    let device = sas.other_device().device_id();
                    return on(self.ended(chat, device, &d, &i).await);
                }
                SasState::Cancelled(c) => return on(cancelled(&c)),
            }
            state = changes.next().await;
        }
    }
}

/// Meldet Anfragen anderer Geräte und Personen, bis der Tresor sperrt.
pub async fn requests(chat: &Chat, on: impl Fn(Compare)) {
    let Ok(client) = chat.client() else { return };
    let (tx, mut rx) = mpsc::unbounded_channel::<(OwnedUserId, String)>();
    let t = tx.clone();
    let direct = client.add_event_handler(move |e: ToDeviceKeyVerificationRequestEvent| {
        let _ = t.send((e.sender, e.content.transaction_id.to_string()));
        std::future::ready(())
    });
    let room = client.add_event_handler(move |e: OriginalSyncRoomMessageEvent| {
        if matches!(e.content.msgtype, MessageType::VerificationRequest(_)) {
            let _ = tx.send((e.sender, e.event_id.to_string()));
        }
        std::future::ready(())
    });
    let _guards = (
        client.event_handler_drop_guard(direct),
        client.event_handler_drop_guard(room),
    );
    while let Some((sender, flow)) = rx.recv().await {
        if chat.check().is_err() {
            return;
        }
        let e = client.encryption();
        // Abgelaufene und eigene Anfragen kennt das SDK nicht als offen.
        let Some(r) = e.get_verification_request(&sender, &flow).await else {
            continue;
        };
        if !wanted(chat, &r).await
            || !matches!(r.state(), VerificationRequestState::Requested { .. })
        {
            continue;
        }
        if let Ok(c) = Compare::new(chat, r).await {
            on(c);
        }
    }
}

/// Eigene Geräte und nicht blockierte Personen aus Direktchats. Andere könnten
/// sonst über jeden gemeinsamen Raum ein Fenster öffnen.
async fn wanted(chat: &Chat, r: &VerificationRequest) -> bool {
    if r.we_started() || r.is_self_verification() {
        return !r.we_started();
    }
    let who = r.other_user_id();
    let room = r.room_id().and_then(|r| chat.client.get_room(r));
    let direct = match room {
        Some(r) => r.is_direct().await.unwrap_or(false),
        None => false,
    };
    direct && !chat.client.is_user_ignored(who).await
}

// ---------------------------------------------------------------- Personen

/// Wie weit die Identität einer Person feststeht.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Known {
    /// Hat noch keine Geräte mit Verschlüsselung.
    None,
    /// Bekannt, aber nicht verglichen.
    Seen,
    Confirmed,
    /// Neue Identität seit dem ersten Kontakt.
    Changed,
    /// Bestätigte Person mit neuer Identität: Senden ist angehalten.
    Broken,
}

async fn identity(chat: &Chat, id: &UserId, ask: bool) -> Result<Option<UserIdentity>> {
    let e = chat.client()?.encryption();
    let known = e.get_user_identity(id).await.map_err(|_| Error::Store)?;
    if known.is_some() || !ask {
        return Ok(known);
    }
    let r = e.request_user_identity(id).await;
    r.map_err(|_| Error::Connect)
}

pub async fn known(chat: &Chat, person: &str) -> Result<Known> {
    let id = UserId::parse(person).map_err(|_| Error::BadAddress)?;
    let i = identity(chat, &id, true).await?;
    chat.check()?;
    Ok(match i {
        None => Known::None,
        Some(i) if i.has_verification_violation() => Known::Broken,
        Some(i) if i.is_verified() => Known::Confirmed,
        Some(_) => Known::Seen,
    })
}

/// Nimmt eine neue Identität hin. War die Person bestätigt, gilt sie danach
/// als nicht bestätigt.
pub async fn accept_change(chat: &Chat, person: &str) -> Result<()> {
    let id = UserId::parse(person).map_err(|_| Error::BadAddress)?;
    let i = identity(chat, &id, false).await?.ok_or(Error::NoIdentity)?;
    let accept = async {
        if i.has_verification_violation() {
            i.withdraw_verification().await
        } else {
            i.pin().await
        }
    };
    chat.bound(accept).await?.map_err(|_| Error::Store)?;
    // Angehaltene Nachrichten erneut versuchen.
    chat.client()?.send_queue().set_enabled(true).await;
    chat.check()
}

/// Personen im Raum, deren Identität sich geändert hat.
pub async fn changed(chat: &Chat, room: &str, on: impl Fn(Vec<(Person, Known)>)) {
    let Ok(room) = rooms::joined(chat, room) else {
        return;
    };
    let watch: crate::Boxed<'_, _> = Box::pin(room.subscribe_to_identity_status_changes());
    let Ok(stream) = watch.await else { return };
    let mut stream = std::pin::pin!(stream);
    let mut open: BTreeMap<OwnedUserId, (Person, Known)> = BTreeMap::new();
    while let Some(l) = stream.next().await {
        for c in l {
            let k = match c.changed_to {
                IdentityState::Pinned | IdentityState::Verified => {
                    open.remove(&c.user_id);
                    continue;
                }
                IdentityState::PinViolation => Known::Changed,
                IdentityState::VerificationViolation => Known::Broken,
            };
            let p = who(chat, &c.user_id, Some(room.clone())).await;
            open.insert(c.user_id, (p, k));
        }
        if chat.check().is_err() {
            return;
        }
        on(open.values().cloned().collect());
    }
}

/// Name und Bild einer Person; ohne Raum aus einem gemeinsamen.
async fn who(chat: &Chat, id: &UserId, room: Option<matrix_sdk::Room>) -> Person {
    let room = room.or_else(|| chat.client.get_dm_room(id));
    let m = match room {
        Some(r) => r.get_member_no_sync(id).await.ok().flatten(),
        None => None,
    };
    match m {
        Some(m) => Person::new(
            id,
            m.display_name(),
            m.name_ambiguous(),
            m.avatar_url().map(ToString::to_string),
        ),
        None => Person::new(id, None, false, None),
    }
}

/// Deutscher Name eines Symbols aus der Matrix-Spezifikation
/// (`data-definitions/sas-emoji.json`, Apache-2.0).
fn german(name: &str) -> &str {
    NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map_or(name, |(_, g)| g)
}

const NAMES: [(&str, &str); 64] = [
    ("Dog", "Hund"),
    ("Cat", "Katze"),
    ("Lion", "Löwe"),
    ("Horse", "Pferd"),
    ("Unicorn", "Einhorn"),
    ("Pig", "Schwein"),
    ("Elephant", "Elefant"),
    ("Rabbit", "Hase"),
    ("Panda", "Panda"),
    ("Rooster", "Hahn"),
    ("Penguin", "Pinguin"),
    ("Turtle", "Schildkröte"),
    ("Fish", "Fisch"),
    ("Octopus", "Oktopus"),
    ("Butterfly", "Schmetterling"),
    ("Flower", "Blume"),
    ("Tree", "Baum"),
    ("Cactus", "Kaktus"),
    ("Mushroom", "Pilz"),
    ("Globe", "Globus"),
    ("Moon", "Mond"),
    ("Cloud", "Wolke"),
    ("Fire", "Feuer"),
    ("Banana", "Banane"),
    ("Apple", "Apfel"),
    ("Strawberry", "Erdbeere"),
    ("Corn", "Mais"),
    ("Pizza", "Pizza"),
    ("Cake", "Kuchen"),
    ("Heart", "Herz"),
    ("Smiley", "Lächeln"),
    ("Robot", "Roboter"),
    ("Hat", "Hut"),
    ("Glasses", "Brille"),
    ("Spanner", "Schraubenschlüssel"),
    ("Santa", "Weihnachtsmann"),
    ("Thumbs Up", "Daumen hoch"),
    ("Umbrella", "Regenschirm"),
    ("Hourglass", "Sanduhr"),
    ("Clock", "Uhr"),
    ("Gift", "Geschenk"),
    ("Light Bulb", "Glühbirne"),
    ("Book", "Buch"),
    ("Pencil", "Bleistift"),
    ("Paperclip", "Büroklammer"),
    ("Scissors", "Schere"),
    ("Lock", "Schloss"),
    ("Key", "Schlüssel"),
    ("Hammer", "Hammer"),
    ("Telephone", "Telefon"),
    ("Flag", "Flagge"),
    ("Train", "Zug"),
    ("Bicycle", "Fahrrad"),
    ("Aeroplane", "Flugzeug"),
    ("Rocket", "Rakete"),
    ("Trophy", "Pokal"),
    ("Ball", "Ball"),
    ("Guitar", "Gitarre"),
    ("Trumpet", "Trompete"),
    ("Bell", "Glocke"),
    ("Anchor", "Anker"),
    ("Headphones", "Kopfhörer"),
    ("Folder", "Ordner"),
    ("Pin", "Stecknadel"),
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn nur_das_erwartete_ziel_zaehlt() {
        use matrix_sdk::ruma::{device_id, user_id};
        let (a, b) = (user_id!("@a:example.org"), user_id!("@b:example.org"));
        let (d, e) = (device_id!("D"), device_id!("E"));
        let none = || [].into_iter();
        let is = |own, l: &[(&UserId, &DeviceId)], i: &[&UserId]| {
            covered(own, (a, d), l.iter().copied(), i.iter().copied())
        };
        // Leere Listen bestätigen nichts.
        assert!(!covered(true, (a, d), none(), [].into_iter()));
        assert!(!covered(false, (a, d), none(), [].into_iter()));
        // Ein anderes Gerät, eine andere Person oder die falsche Art auch nicht.
        assert!(!is(true, &[(a, e), (b, d)], &[a]));
        assert!(!is(false, &[(a, d)], &[b]));
        assert!(is(true, &[(a, e), (a, d)], &[]));
        assert!(is(false, &[], &[b, a]));
    }

    #[tokio::test]
    async fn fehlende_unterschrift_ist_kein_erfolg() {
        let after = async |n| {
            let mut asked = 0;
            let ok = proven(Duration::ZERO, || {
                asked += 1;
                Box::pin(std::future::ready(asked == n))
            });
            (ok.await, asked)
        };
        assert_eq!(after(0).await, (false, PROOFS));
        assert_eq!(after(PROOFS).await, (true, PROOFS));
        assert_eq!(after(3).await, (true, 3));
    }

    #[test]
    fn symbole_heissen_deutsch_und_eindeutig() {
        assert_eq!(german("Dog"), "Hund");
        assert_eq!(german("Thumbs up"), "Daumen hoch");
        assert_eq!(german("Neu"), "Neu");
        let all: HashSet<&str> = NAMES.iter().map(|(_, g)| *g).collect();
        assert_eq!(all.len(), NAMES.len());
    }
}
