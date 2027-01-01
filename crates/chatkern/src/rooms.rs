//! Raumliste: was die Oberfläche zeigt, ohne Schlüssel und Token.

use std::collections::BTreeMap;
use std::time::Duration;

use matrix_sdk::notification_settings::RoomNotificationMode;
use matrix_sdk::ruma::events::ignored_user_list::IgnoredUserListEventContent;
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, RoomId, UserId};
use matrix_sdk::store::{ComposerDraft, ComposerDraftType};
use matrix_sdk::{RoomDisplayName, RoomState};
use matrix_sdk_ui::timeline::{LatestEventValue, LatestEventValueLocalState, RoomExt};
use serde::Serialize;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::time::Instant;

use crate::timeline::{Person, person, summary};
use crate::{Chat, Error, Result, text};

/// Abstand zwischen zwei Meldungen der Liste; dazwischen sammelt sie.
pub(crate) const GATHER: Duration = Duration::from_millis(150);
/// Längster Entwurf. Er darf länger sein als eine Nachricht, damit beim Kürzen
/// nichts verloren geht.
const MAX_DRAFT: usize = 200_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub id: String,
    pub name: String,
    /// Direktnachricht mit einer Person.
    pub direct: bool,
    pub encrypted: bool,
    /// Adresse des Bilds (`mxc://`). Bei Einladungen leer.
    pub avatar: Option<String>,
    /// Einladung: Wer hat eingeladen?
    pub invited: bool,
    /// Einladung in einen Space statt in einen Raum.
    pub space: bool,
    pub inviter: Option<Person>,
    pub unread: u64,
    pub mentioned: bool,
    /// Stummgeschaltet: keine Mitteilungen.
    pub muted: bool,
    /// Favorit (`m.favourite`); gilt im Konto, also auch in anderen Apps.
    pub favourite: bool,
    pub last: Option<Last>,
    /// Zeit der letzten Nachricht, in Millisekunden seit 1970.
    pub time: Option<u64>,
}

/// Letzte Nachricht als Vorschau.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Last {
    pub sender: String,
    pub own: bool,
    pub text: String,
    /// Eine eigene Nachricht wartet noch oder ließ sich nicht senden.
    pub unsent: bool,
}

/// Meldet die Raumliste sofort und nach jeder Änderung, bis der Tresor sperrt.
pub async fn watch(chat: &Chat, on: impl Fn(&[Room])) {
    let Ok(client) = chat.client() else { return };
    let Ok(rules) = chat.rules().await else {
        return;
    };
    let mut rules = rules.subscribe_to_changes();
    let mut updates = client.room_info_notable_update_receiver();
    let mut known: BTreeMap<OwnedRoomId, Room> = BTreeMap::new();
    let mut shown: Option<Vec<Room>> = None;
    // `None`: alle Räume neu lesen.
    let mut changed: Option<Vec<OwnedRoomId>> = None;
    // Die erste Änderung gilt sofort, was kurz danach kommt gesammelt.
    let mut ready;
    loop {
        match changed.take() {
            Some(ids) => {
                for id in ids {
                    match view(chat, &id).await {
                        Some(v) => known.insert(id, v),
                        None => known.remove(&id),
                    };
                }
            }
            None => {
                known.clear();
                for r in client.rooms() {
                    if let Some(v) = view(chat, r.room_id()).await {
                        known.insert(r.room_id().to_owned(), v);
                    }
                }
            }
        }
        if chat.check().is_err() {
            return;
        }
        let list = sorted(&known);
        if shown.as_ref() != Some(&list) {
            on(&list);
            shown = Some(list);
        }
        ready = Instant::now() + GATHER;
        let next = tokio::select! {
            u = updates.recv() => u,
            // Andere Mitteilungsregeln: Welche Räume stumm sind, steht dort.
            Ok(()) | Err(RecvError::Lagged(_)) = rules.recv() => continue,
        };
        let mut ids = match next {
            Ok(u) => vec![u.room_id],
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        tokio::time::sleep_until(ready).await;
        changed = loop {
            match updates.try_recv() {
                Ok(u) if !ids.contains(&u.room_id) => ids.push(u.room_id),
                Ok(_) => {}
                Err(TryRecvError::Lagged(_)) => break None,
                Err(_) => break Some(ids),
            }
        };
    }
}

/// Einladungen zuerst, dann nach der letzten Nachricht.
fn sorted(known: &BTreeMap<OwnedRoomId, Room>) -> Vec<Room> {
    let mut l: Vec<Room> = known.values().cloned().collect();
    l.sort_by(|a, b| {
        (b.invited, b.time)
            .cmp(&(a.invited, a.time))
            .then_with(|| a.name.cmp(&b.name))
    });
    l
}

async fn view(chat: &Chat, id: &RoomId) -> Option<Room> {
    let room = chat.client().ok()?.get_room(id)?;
    let invited = match room.state() {
        RoomState::Joined => false,
        RoomState::Invited => true,
        _ => return None,
    };
    // Eigene Spaces zeigt `spaces::watch`.
    if room.is_space() && !invited {
        return None;
    }
    let name = match room.display_name().await {
        Ok(
            RoomDisplayName::Named(n)
            | RoomDisplayName::Aliased(n)
            | RoomDisplayName::Calculated(n)
            | RoomDisplayName::EmptyWas(n),
        ) => text::name(&n),
        _ => String::new(),
    };
    let inviter = match invited {
        true => room.invite_details().await.ok().map(|i| {
            let m = i.inviter.as_ref();
            Person::new(&i.inviter_id, m.and_then(|m| m.display_name()), true, None)
        }),
        false => None,
    };
    let (last, time) = match invited {
        true => (None, None),
        false => last(&room).await,
    };
    Some(Room {
        id: id.to_string(),
        name: match name.is_empty() {
            true => "Leerer Raum".into(),
            false => name,
        },
        direct: room.is_dm(),
        encrypted: room.encryption_state().is_encrypted(),
        avatar: avatar(&room, invited),
        invited,
        space: room.is_space(),
        inviter,
        unread: match invited {
            true => 0,
            // „Als ungelesen markiert“ zählt wie eine Nachricht.
            false => room
                .num_unread_messages()
                .max(u64::from(room.is_marked_unread())),
        },
        mentioned: room.num_unread_mentions() > 0,
        favourite: !invited && room.is_favourite(),
        muted: match chat.rules().await {
            Ok(r) => {
                let mode = r.get_user_defined_room_notification_mode(id).await;
                mode == Some(RoomNotificationMode::Mute)
            }
            Err(_) => false,
        },
        last,
        time,
    })
}

/// Bild des Raums, in Direktnachrichten das der Person. Bei Einladungen
/// keines: Es käme von Unbekannten.
fn avatar(room: &matrix_sdk::Room, invited: bool) -> Option<String> {
    if invited {
        return None;
    }
    let hero = || {
        let heroes = room.clone_info().heroes().to_vec();
        match heroes.as_slice() {
            [one] if room.is_dm() => one.avatar_url.clone(),
            _ => None,
        }
    };
    room.avatar_url().or_else(hero).map(|u| u.to_string())
}

async fn last(room: &matrix_sdk::Room) -> (Option<Last>, Option<u64>) {
    let (who, own, content, time, unsent) = match RoomExt::latest_event(room).await {
        LatestEventValue::Remote {
            timestamp,
            sender,
            is_own,
            profile,
            content,
        } => (person(&sender, &profile), is_own, content, timestamp, false),
        LatestEventValue::Local {
            timestamp,
            sender,
            profile,
            content,
            state,
        } => {
            let sent = matches!(state, LatestEventValueLocalState::HasBeenSent);
            (person(&sender, &profile), true, content, timestamp, !sent)
        }
        _ => return (None, None),
    };
    // Absender können eine Zeit in der Zukunft angeben und stünden sonst immer
    // oben.
    let time = time.min(MilliSecondsSinceUnixEpoch::now());
    let last = summary(&content).map(|t| Last {
        sender: who.name,
        own,
        text: text::preview(&t),
        unsent,
    });
    (last, Some(time.0.into()))
}

/// Nimmt eine Einladung an.
pub async fn join(chat: &Chat, id: &str) -> Result<()> {
    let room = invitation(chat, id)?;
    chat.bound(room.join()).await?.map_err(|_| Error::Join)?;
    chat.check()
}

/// Lehnt eine Einladung ab.
pub async fn decline(chat: &Chat, id: &str) -> Result<()> {
    let room = invitation(chat, id)?;
    let r = chat.bound(room.leave()).await?;
    r.map_err(|_| Error::Decline)?;
    chat.check()
}

/// Raum, in den die Nutzerin oder der Nutzer schreiben kann.
pub fn joined(chat: &Chat, id: &str) -> Result<matrix_sdk::Room> {
    find(chat, id).and_then(|r| match r.state() {
        RoomState::Joined => Ok(r),
        _ => Err(Error::NoRoom),
    })
}

/// Ein unbestätigtes Gerät kann in verschlüsselten Räumen nicht senden.
pub(crate) async fn confirmed(client: &matrix_sdk::Client) -> Result<()> {
    match client.encryption().get_own_device().await {
        Ok(Some(d)) if d.is_cross_signed_by_owner() => Ok(()),
        _ => Err(Error::Unconfirmed),
    }
}

pub(crate) async fn encrypted(room: &matrix_sdk::Room) -> Result<bool> {
    let state = room.latest_encryption_state().await;
    state.map(|s| s.is_encrypted()).map_err(|_| Error::Send)
}

/// Verschlüsselter Direktchat mit einer Person. Gibt es keinen, legt die App
/// ihn an und lädt sie ein, aber nur, wenn sie dort auch senden kann.
pub async fn direct(chat: &Chat, person: &str) -> Result<matrix_sdk::Room> {
    let client = chat.client()?;
    let id = UserId::parse(person.trim()).map_err(|_| Error::BadAddress)?;
    if client.user_id() == Some(&*id) {
        return Err(Error::BadAddress);
    }
    let room = match client.get_dm_room(&id) {
        Some(r) if encrypted(&r).await? => r,
        Some(_) => return Err(Error::OpenDirect),
        None => {
            confirmed(client).await?;
            let create: crate::Boxed<'_, _> = Box::pin(client.create_dm(&id));
            chat.bound(create).await?.map_err(|_| Error::Invite)?
        }
    };
    chat.check()?;
    Ok(room)
}

fn invitation(chat: &Chat, id: &str) -> Result<matrix_sdk::Room> {
    find(chat, id).and_then(|r| match r.state() {
        RoomState::Invited => Ok(r),
        _ => Err(Error::NoRoom),
    })
}

pub(crate) fn find(chat: &Chat, id: &str) -> Result<matrix_sdk::Room> {
    let id = RoomId::parse(id).map_err(|_| Error::NoRoom)?;
    chat.client()?.get_room(&id).ok_or(Error::NoRoom)
}

/// Blockierte Personen: Der Server schickt ihre Nachrichten und Einladungen
/// nicht mehr. Die Liste gilt für das Konto, also auf allen Geräten.
pub async fn blocked(chat: &Chat) -> Result<Vec<String>> {
    let list = chat
        .client()?
        .account()
        .account_data::<IgnoredUserListEventContent>()
        .await;
    let list = list.map_err(|_| Error::Store)?;
    chat.check()?;
    Ok(list
        .and_then(|l| l.deserialize().ok())
        .map(|l| l.ignored_users.keys().map(|u| u.to_string()).collect())
        .unwrap_or_default())
}

pub async fn block(chat: &Chat, person: &str, on: bool) -> Result<()> {
    let account = chat.client()?.account();
    let id = UserId::parse(person).map_err(|_| Error::BadAddress)?;
    let change = async {
        match on {
            true => account.ignore_user(&id).await,
            false => account.unignore_user(&id).await,
        }
    };
    let r = chat.bound(change).await?;
    r.map_err(|_| Error::Block)?;
    chat.check()
}

/// Merkt sich eine angefangene Nachricht im Tresor; leer löscht sie.
pub async fn set_draft(chat: &Chat, room: &str, body: &str) -> Result<()> {
    let room = joined(chat, room)?;
    if body.len() > MAX_DRAFT {
        return Err(Error::TooLong);
    }
    let r = match body.trim().is_empty() {
        true => room.clear_composer_draft(None).await,
        false => {
            let draft = ComposerDraft {
                plain_text: body.to_owned(),
                html_text: None,
                draft_type: ComposerDraftType::NewMessage,
                attachments: Vec::new(),
            };
            room.save_composer_draft(draft, None).await
        }
    };
    r.map_err(|_| Error::Store)
}
