//! Neue Nachrichten für Systemmeldungen. Welche zählen, bestimmen die
//! Mitteilungsregeln des Matrix-Kontos, die auch andere Matrix-Programme nutzen.

use std::time::Duration;

use matrix_sdk::deserialized_responses::RawAnySyncOrStrippedTimelineEvent as Event;
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::room::message::Relation;
use matrix_sdk::ruma::events::{
    AnyStrippedStateEvent, AnySyncMessageLikeEvent as Like, AnySyncTimelineEvent,
};
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedUserId, UserId};
use matrix_sdk::sync::Notification;
use matrix_sdk::{Client, Room};

use crate::timeline::{Person, Style, body};
use crate::{Chat, Result, text};

/// So viel darf die Uhr des Absenders nachgehen.
const SKEW: Duration = Duration::from_secs(60);

/// Eine Meldung. Alle Texte sind fremd, gekürzt und ohne Steuerzeichen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub room: String,
    /// Name des Raums. `None`: Direktchat.
    pub place: Option<String>,
    pub sender: String,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Text(String),
    /// Der Schlüssel fehlt noch.
    Unreadable,
    Invitation,
}

/// Meldet neue Nachrichten, solange die Verbindung besteht. Was vor dem Aufruf
/// ankam, zeigt die Raumliste; dafür gibt es keine Meldung.
pub async fn watch(chat: &Chat, on: impl Fn(Alert) + Send + Sync + 'static) -> Result<()> {
    let since = MilliSecondsSinceUnixEpoch::now().0.into();
    let since: u64 = u64::saturating_sub(since, SKEW.as_millis() as u64);
    let on = std::sync::Arc::new(on);
    chat.client()?
        .register_notification_handler(move |n: Notification, room: Room, client: Client| {
            let on = std::sync::Arc::clone(&on);
            async move {
                if let Some(a) = alert(&n, &room, &client, since).await {
                    on(a);
                }
            }
        })
        .await;
    Ok(())
}

async fn alert(n: &Notification, room: &Room, client: &Client, since: u64) -> Option<Alert> {
    if !n.actions.iter().any(|a| a.should_notify()) {
        return None;
    }
    let (sender, what) = match &n.event {
        Event::Sync(e) => {
            let e = e.deserialize().ok()?;
            if u64::from(e.origin_server_ts().0) < since {
                return None;
            }
            (e.sender().to_owned(), new_message(&e)?)
        }
        Event::Stripped(e) => match e.deserialize().ok()? {
            AnyStrippedStateEvent::RoomMember(m)
                if m.content.membership == MembershipState::Invite =>
            {
                (m.sender, What::Invitation)
            }
            _ => return None,
        },
    };
    if client.user_id() == Some(&*sender) || client.is_user_ignored(&sender).await {
        return None;
    }
    let invited = what == What::Invitation;
    Some(Alert {
        room: room.room_id().to_string(),
        place: match room.is_dm() || invited {
            true => None,
            false => room
                .display_name()
                .await
                .ok()
                .map(|n| text::name(&n.to_string())),
        },
        // Namen Unbekannter wären frei erfunden: bei Einladungen die Adresse.
        sender: match invited {
            true => sender.to_string(),
            false => name(room, sender).await,
        },
        what,
    })
}

async fn name(room: &Room, id: OwnedUserId) -> String {
    let of = |id: &UserId, name: Option<&str>, same: bool| Person::new(id, name, same, None).name;
    match room.get_member_no_sync(&id).await {
        Ok(Some(m)) => of(&id, m.display_name(), m.name_ambiguous()),
        _ => of(&id, None, false),
    }
}

fn new_message(e: &AnySyncTimelineEvent) -> Option<What> {
    let AnySyncTimelineEvent::MessageLike(e) = e else {
        return None;
    };
    match e {
        Like::RoomMessage(m) => {
            let c = &m.as_original()?.content;
            // Eine Bearbeitung ist keine neue Nachricht.
            if matches!(c.relates_to, Some(Relation::Replacement(_))) {
                return None;
            }
            let (style, t) = body(&c.msgtype);
            let t = text::preview(&t);
            (style != Style::Notice).then_some(What::Text(t))
        }
        Like::RoomEncrypted(m) => m.as_original().map(|_| What::Unreadable),
        Like::Sticker(s) => s
            .as_original()
            .map(|s| What::Text(format!("Sticker: {}", text::name(&s.content.body)))),
        _ => None,
    }
}
