//! Räume anlegen, finden und verwalten (#215, Schritt 7): Mitglieder, Rollen,
//! Mitteilungen, angeheftete Nachrichten, Sprung zu einem Datum.
//!
//! Was erlaubt ist, entscheidet der Homeserver. Die Angaben in [`Can`] sagen
//! nur, welche Knöpfe Sinn haben.

use matrix_sdk::notification_settings::RoomNotificationMode;
use matrix_sdk::room::RoomMemberRole;
use matrix_sdk::ruma::api::Direction;
use matrix_sdk::ruma::api::client::directory::get_public_rooms_filtered::v3::Request as Find;
use matrix_sdk::ruma::api::client::room::Visibility;
use matrix_sdk::ruma::api::client::room::create_room::v3::{
    CreationContent, Request as Create, RoomPreset,
};
use matrix_sdk::ruma::api::client::room::get_event_by_timestamp::v1::Request as At;
use matrix_sdk::ruma::directory::Filter;
use matrix_sdk::ruma::events::room::encryption::RoomEncryptionEventContent;
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::{AnySyncTimelineEvent, InitialStateEvent, StateEventType};
use matrix_sdk::ruma::matrix_uri::MatrixId;
use matrix_sdk::ruma::room::RoomType;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{
    EventId, MatrixToUri, MatrixUri, MilliSecondsSinceUnixEpoch, OwnedRoomOrAliasId,
    OwnedServerName, OwnedUserId, RoomOrAliasId, ServerName, UInt, UserId,
};
use matrix_sdk::{Room, RoomMemberships, ruma};
use matrix_sdk_ui::timeline::TimelineItemContent;
use serde::{Deserialize, Serialize};

use crate::rooms::{self, find, joined};
use crate::timeline::{Person, summary};
use crate::{Chat, Error, Result, text};

/// So viele Mitglieder zeigt die App; die Zahl nennt sie immer.
const MAX_MEMBERS: usize = 2_000;
/// So viele angeheftete Nachrichten zeigt sie, die neuesten zuerst.
const MAX_PINNED: usize = 20;
/// Treffer im Verzeichnis öffentlicher Räume.
const FOUND: u32 = 30;
/// Zeichen des Themas.
const MAX_TOPIC: usize = 2_000;

/// Angaben für einen neuen Raum.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct New {
    pub name: String,
    pub topic: String,
    pub encrypted: bool,
    /// Fasst Räume zusammen und hat selbst keine Nachrichten.
    pub space: bool,
    /// Steht im Verzeichnis des Servers, jeder kann beitreten.
    pub public: bool,
    /// Matrix-Adressen.
    pub invite: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// Hat den Raum angelegt; die Rolle lässt sich nicht nehmen.
    Creator,
    Admin,
    Moderator,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    #[serde(flatten)]
    pub person: Person,
    pub role: Role,
    pub invited: bool,
    pub banned: bool,
    pub own: bool,
    /// Ich darf die Person entfernen, ausschließen oder ihre Rolle ändern.
    pub kick: bool,
    pub ban: bool,
    pub promote: bool,
}

/// Was ich in diesem Raum darf.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Can {
    pub invite: bool,
    pub name: bool,
    pub topic: bool,
    pub pin: bool,
}

/// Welche Nachrichten sich melden. Gilt für das Konto, also auf allen Geräten.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Wie im Konto eingestellt.
    Default,
    All,
    Mentions,
    Mute,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pinned {
    pub event: String,
    /// Absender; leer, wenn die Nachricht nicht geladen ist.
    pub sender: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub id: String,
    pub topic: String,
    /// Öffentliche Adresse (`#name:server`).
    pub address: Option<String>,
    pub public: bool,
    pub count: u64,
    pub members: Vec<Member>,
    pub can: Can,
    pub mode: Mode,
    pub pinned: Vec<Pinned>,
}

/// Treffer im Verzeichnis öffentlicher Räume. Alle Angaben sind fremd.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    /// Adresse zum Beitreten.
    pub address: String,
    pub name: String,
    pub topic: String,
    pub members: u64,
    /// Kennung des Raums, wenn ich schon Mitglied bin.
    pub joined: Option<String>,
}

pub(crate) fn topic(s: &str) -> String {
    text::clean(s).trim().chars().take(MAX_TOPIC).collect()
}

fn user(id: &str) -> Result<OwnedUserId> {
    UserId::parse(id.trim()).map_err(|_| Error::BadAddress)
}

/// Legt einen Raum an und nennt seine Kennung.
pub async fn create(chat: &Chat, new: &New) -> Result<String> {
    let client = chat.client()?;
    let name = text::name(&new.name);
    if name.is_empty() {
        return Err(Error::NoName);
    }
    let invite: Result<Vec<_>> = new.invite.iter().map(|i| user(i)).collect();
    let mut r = Create::new();
    r.name = Some(name);
    r.topic = Some(topic(&new.topic)).filter(|t| !t.is_empty());
    r.invite = invite?;
    (r.preset, r.visibility) = match new.public {
        true => (Some(RoomPreset::PublicChat), Visibility::Public),
        false => (Some(RoomPreset::PrivateChat), Visibility::Private),
    };
    if new.space {
        let mut c = CreationContent::new();
        c.room_type = Some(RoomType::Space);
        r.creation_content = Some(Raw::new(&c).map_err(|_| Error::Create)?);
    }
    if new.encrypted && !new.space {
        rooms::confirmed(client).await?;
        let content = RoomEncryptionEventContent::with_recommended_defaults();
        let state = InitialStateEvent::with_empty_state_key(content);
        r.initial_state = vec![state.to_raw_any()];
    }
    let create: crate::Boxed<'_, _> = Box::pin(client.create_room(r));
    let room = chat.bound(create).await?.map_err(|_| Error::Create)?;
    chat.check()?;
    Ok(room.room_id().to_string())
}

/// Raum aus einer Adresse, Kennung oder einem Link (`matrix.to`, `matrix:`).
fn address(s: &str) -> Result<(OwnedRoomOrAliasId, Vec<OwnedServerName>)> {
    let s = s.trim();
    let (id, via) = if let Ok(u) = MatrixToUri::parse(s) {
        (u.id().clone(), u.via().to_vec())
    } else if let Ok(u) = MatrixUri::parse(s) {
        (u.id().clone(), u.via().to_vec())
    } else {
        let id = RoomOrAliasId::parse(s).map_err(|_| Error::BadRoom)?;
        return Ok((id, Vec::new()));
    };
    let id = match id {
        MatrixId::Room(r) => r.into(),
        MatrixId::RoomAlias(a) => a.into(),
        MatrixId::Event(r, _) => r,
        _ => return Err(Error::BadRoom),
    };
    Ok((id, via))
}

/// Tritt einem Raum bei und nennt seine Kennung.
pub async fn join(chat: &Chat, at: &str) -> Result<String> {
    let client = chat.client()?;
    let (id, mut via) = address(at)?;
    // Ohne Angabe kennt der eigene Server vielleicht nur den Server der Adresse.
    if let (true, Some(s)) = (via.is_empty(), id.server_name()) {
        via.push(s.to_owned());
    }
    let join: crate::Boxed<'_, _> = Box::pin(client.join_room_by_id_or_alias(&id, &via));
    let room = chat.bound(join).await?.map_err(|_| Error::Join)?;
    chat.check()?;
    Ok(room.room_id().to_string())
}

/// Sucht im Verzeichnis öffentlicher Räume, auf Wunsch auf einem anderen
/// Server.
pub async fn find_public(chat: &Chat, query: &str, server: &str) -> Result<Vec<Found>> {
    let client = chat.client()?;
    let mut r = Find::new();
    r.limit = Some(FOUND.into());
    r.server = match server.trim() {
        "" => None,
        s => Some(ServerName::parse(s).map_err(|_| Error::BadServer)?),
    };
    let mut filter = Filter::new();
    filter.generic_search_term = Some(query.trim().to_owned()).filter(|q| !q.is_empty());
    r.filter = filter;
    let l = client.public_rooms_filtered(r).await;
    let l = l.map_err(|_| Error::Directory)?;
    chat.check()?;
    let found = l.chunk.into_iter().filter(|c| c.room_type.is_none());
    Ok(found
        .map(|c| {
            let address = c.canonical_alias.as_ref();
            let address = address.map_or_else(|| c.room_id.to_string(), ToString::to_string);
            let name = c.name.as_deref().map(text::name).unwrap_or_default();
            Found {
                name: if name.is_empty() {
                    address.clone()
                } else {
                    name
                },
                topic: topic(c.topic.as_deref().unwrap_or_default()),
                members: c.num_joined_members.into(),
                joined: client
                    .get_room(&c.room_id)
                    .filter(|r| r.state() == matrix_sdk::RoomState::Joined)
                    .map(|r| r.room_id().to_string()),
                address,
            }
        })
        .collect())
}

fn role(r: RoomMemberRole) -> Role {
    match r {
        RoomMemberRole::Creator => Role::Creator,
        RoomMemberRole::Administrator => Role::Admin,
        RoomMemberRole::Moderator => Role::Moderator,
        RoomMemberRole::User => Role::User,
    }
}

/// Alles für den Detailbereich.
pub async fn details(chat: &Chat, id: &str) -> Result<Details> {
    let room = joined(chat, id)?;
    let me = room.own_user_id();
    let load: crate::Boxed<'_, _> =
        Box::pin(room.members(RoomMemberships::ACTIVE | RoomMemberships::BAN));
    let list = load.await.map_err(|_| Error::Connect)?;
    let power = room.power_levels_or_default().await;
    let may = |t: StateEventType| power.user_can_send_state(me, t);
    let mut members: Vec<Member> = list
        .iter()
        .map(|m| {
            let id = m.user_id();
            let avatar = m.avatar_url().map(|u| u.to_string());
            let banned = *m.membership() == MembershipState::Ban;
            let own = id == me;
            Member {
                person: Person::new(id, m.display_name(), m.name_ambiguous(), avatar),
                role: role(m.suggested_role_for_power_level()),
                invited: *m.membership() == MembershipState::Invite,
                banned,
                own,
                kick: !own && !banned && power.user_can_kick_user(me, id),
                ban: !own
                    && match banned {
                        true => power.user_can_unban_user(me, id),
                        false => power.user_can_ban_user(me, id),
                    },
                promote: !own && !banned && power.user_can_change_user_power_level(me, id),
            }
        })
        .collect();
    members.sort_by_cached_key(|m| {
        let rank = match m.role {
            Role::Creator => 0,
            Role::Admin => 1,
            Role::Moderator => 2,
            Role::User => 3,
        };
        (m.banned, m.invited, rank, m.person.name.to_lowercase())
    });
    let count = members.iter().filter(|m| !m.invited && !m.banned).count() as u64;
    members.truncate(MAX_MEMBERS);
    let details = Details {
        id: room.room_id().to_string(),
        topic: topic(&room.topic().unwrap_or_default()),
        address: room.canonical_alias().map(|a| a.to_string()),
        public: room.is_public().unwrap_or(false),
        count,
        members,
        can: Can {
            invite: power.user_can_invite(me),
            name: may(StateEventType::RoomName),
            topic: may(StateEventType::RoomTopic),
            pin: may(StateEventType::RoomPinnedEvents),
        },
        mode: mode(chat, &room).await?,
        pinned: pinned(&room).await,
    };
    chat.check()?;
    Ok(details)
}

async fn mode(chat: &Chat, room: &Room) -> Result<Mode> {
    let set = chat.rules().await?;
    let m = set.get_user_defined_room_notification_mode(room.room_id());
    Ok(match m.await {
        None => Mode::Default,
        Some(RoomNotificationMode::AllMessages) => Mode::All,
        Some(RoomNotificationMode::MentionsAndKeywordsOnly) => Mode::Mentions,
        Some(RoomNotificationMode::Mute) => Mode::Mute,
    })
}

pub async fn set_mode(chat: &Chat, id: &str, mode: Mode) -> Result<()> {
    let room = joined(chat, id)?;
    let set = chat.rules().await?;
    let id = room.room_id();
    let m = match mode {
        Mode::Default => None,
        Mode::All => Some(RoomNotificationMode::AllMessages),
        Mode::Mentions => Some(RoomNotificationMode::MentionsAndKeywordsOnly),
        Mode::Mute => Some(RoomNotificationMode::Mute),
    };
    let change = async {
        match m {
            None => set.delete_user_defined_room_rules(id).await,
            Some(m) => set.set_room_notification_mode(id, m).await,
        }
    };
    let r = chat.bound(change).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

/// Nimmt den Raum in die Favoriten auf oder heraus.
pub async fn set_favourite(chat: &Chat, id: &str, on: bool) -> Result<()> {
    let room = joined(chat, id)?;
    let r = chat.bound(room.set_is_favourite(on, None)).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

/// Wörter, bei denen sich jeder Raum meldet.
pub async fn keywords(chat: &Chat) -> Result<Vec<String>> {
    let set = chat.rules().await?;
    let l = set.enabled_keywords().await;
    chat.check()?;
    Ok(l.iter().map(|k| text::name(k)).collect())
}

pub async fn set_keyword(chat: &Chat, word: &str, on: bool) -> Result<()> {
    let set = chat.rules().await?;
    let r = match on {
        true => {
            let word = text::name(word);
            if word.is_empty() {
                return Err(Error::Manage);
            }
            chat.bound(set.add_keyword(word)).await?
        }
        false => {
            // Angezeigt wird die bereinigte Fassung.
            let l = set.enabled_keywords().await;
            match l.iter().find(|k| text::name(k) == word) {
                Some(k) => chat.bound(set.remove_keyword(k)).await?,
                None => return Ok(()),
            }
        }
    };
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

async fn pinned(room: &Room) -> Vec<Pinned> {
    let ids = match room.pinned_event_ids() {
        Some(l) => l,
        None => match room.load_pinned_events().await {
            Ok(l) => l.unwrap_or_default(),
            Err(_) => Vec::new(),
        },
    };
    let load = ids.iter().rev().take(MAX_PINNED).map(|id| async move {
        let none = || Pinned {
            event: id.to_string(),
            sender: String::new(),
            text: "Nachricht nicht geladen".into(),
        };
        let load: crate::Boxed<'_, _> = Box::pin(room.load_or_fetch_event(id, None));
        let Ok(e) = load.await else { return none() };
        let sender = match e.raw().deserialize() {
            Ok(AnySyncTimelineEvent::MessageLike(m)) => m.sender().to_owned(),
            _ => return none(),
        };
        let content = TimelineItemContent::from_event(room, e).await;
        let Some(t) = content.as_ref().and_then(summary) else {
            return none();
        };
        let name = match room.get_member_no_sync(&sender).await {
            Ok(Some(m)) => Person::new(&sender, m.display_name(), m.name_ambiguous(), None),
            _ => Person::new(&sender, None, false, None),
        };
        Pinned {
            event: id.to_string(),
            sender: name.name,
            text: text::preview(&t),
        }
    });
    futures_util::future::join_all(load).await
}

/// Heftet eine Nachricht für alle an oder löst sie.
pub async fn pin(chat: &Chat, id: &str, event: &str, on: bool) -> Result<()> {
    let room = joined(chat, id)?;
    let event = EventId::parse(event).map_err(|_| Error::NoMessage)?;
    let change = async {
        match on {
            true => room.pin_event(&event).await,
            false => room.unpin_event(&event).await,
        }
    };
    let r = chat.bound(change).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

pub async fn set_name(chat: &Chat, id: &str, name: &str) -> Result<()> {
    let room = joined(chat, id)?;
    let name = text::name(name);
    if name.is_empty() {
        return Err(Error::NoName);
    }
    let r = chat.bound(room.set_name(name)).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

pub async fn set_topic(chat: &Chat, id: &str, new: &str) -> Result<()> {
    let room = joined(chat, id)?;
    let new = topic(new);
    let r = chat.bound(room.set_room_topic(&new)).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

pub async fn invite(chat: &Chat, id: &str, person: &str) -> Result<()> {
    let room = joined(chat, id)?;
    let send: crate::Boxed<'_, _> = Box::pin(async {
        let person = user(person)?;
        let r = room.invite_user_by_id(&person).await;
        r.map_err(|_| Error::Invite)
    });
    chat.bound(send).await??;
    chat.check()
}

/// Entfernt eine Person oder zieht ihre Einladung zurück. Sie kann wieder
/// eingeladen werden.
pub async fn kick(chat: &Chat, id: &str, person: &str) -> Result<()> {
    let room = joined(chat, id)?;
    let person = user(person)?;
    let r = chat.bound(room.kick_user(&person, None)).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

/// Schließt eine Person dauerhaft aus oder hebt das auf.
pub async fn ban(chat: &Chat, id: &str, person: &str, on: bool) -> Result<()> {
    let room = joined(chat, id)?;
    let person = user(person)?;
    let change = async {
        match on {
            true => room.ban_user(&person, None).await,
            false => room.unban_user(&person, None).await,
        }
    };
    let r = chat.bound(change).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

pub async fn set_role(chat: &Chat, id: &str, person: &str, role: Role) -> Result<()> {
    let room = joined(chat, id)?;
    let level = match role {
        Role::Creator => return Err(Error::Manage),
        Role::Admin => ruma::int!(100),
        Role::Moderator => ruma::int!(50),
        Role::User => ruma::int!(0),
    };
    let person = user(person)?;
    let change = room.update_power_levels(vec![(&person, level)]);
    let r = chat.bound(change).await?;
    r.map_err(|_| Error::Manage)?;
    chat.check()
}

pub async fn leave(chat: &Chat, id: &str) -> Result<()> {
    let room = joined(chat, id)?;
    let leave: crate::Boxed<'_, _> = Box::pin(room.leave());
    chat.bound(leave).await?.map_err(|_| Error::Manage)?;
    chat.check()
}

/// Erste Nachricht ab einem Zeitpunkt (Millisekunden seit 1970), sonst die
/// letzte davor.
pub async fn at_time(chat: &Chat, id: &str, time: u64) -> Result<String> {
    let room = find(chat, id)?;
    let ts = UInt::try_from(time).map_err(|_| Error::Place)?;
    let ts = MilliSecondsSinceUnixEpoch(ts);
    for dir in [Direction::Forward, Direction::Backward] {
        let r = At::new(room.room_id().to_owned(), ts, dir);
        if let Ok(r) = chat.client()?.send(r).await {
            chat.check()?;
            return Ok(r.event_id.to_string());
        }
    }
    Err(Error::Place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adressen_und_links_fuehren_zum_raum() {
        let id = |s: &str| address(s).map(|(id, via)| (id.to_string(), via.len()));
        let alias = "#team:example.org";
        assert_eq!(id(" #team:example.org ").unwrap(), (alias.into(), 0));
        let link = "https://matrix.to/#/%23team%3Aexample.org";
        assert_eq!(id(link).unwrap(), (alias.into(), 0));
        let via = "https://matrix.to/#/!abc:example.org?via=a.example.org&via=b.example.org";
        assert_eq!(id(via).unwrap(), ("!abc:example.org".into(), 2));
        assert_eq!(id("matrix:r/team:example.org").unwrap(), (alias.into(), 0));
        for bad in ["", "team", "@erika:example.org", "https://example.org/#/x"] {
            assert!(matches!(id(bad), Err(Error::BadRoom)), "{bad}");
        }
        assert!(matches!(
            id("https://matrix.to/#/@erika:example.org"),
            Err(Error::BadRoom)
        ));
    }
}
