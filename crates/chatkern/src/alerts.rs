//! Neue Nachrichten für Systemmeldungen. Welche zählen, bestimmen die
//! Mitteilungsregeln des Matrix-Kontos, die auch andere Matrix-Programme nutzen,
//! oder auf Wunsch nur die Einstellung des Raums ([`Alert::ruled`]).

use std::time::Duration;

use matrix_sdk::deserialized_responses::RawAnySyncOrStrippedTimelineEvent as Event;
use matrix_sdk::notification_settings::{NotificationSettings, RoomNotificationMode};
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::room::message::Relation;
use matrix_sdk::ruma::events::{
    AnyStrippedStateEvent, AnySyncMessageLikeEvent as Like, AnySyncTimelineEvent,
};
use matrix_sdk::ruma::push::Action;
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
    /// Die Regeln des Kontos sehen eine Meldung vor. `false`: nur, wer alle
    /// Nachrichten gemeldet haben will; der Raum hat keine eigene Einstellung.
    pub ruled: bool,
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
    let rules = chat.rules().await?.clone();
    let client = chat.client()?;
    let messages = std::sync::Arc::clone(&on);
    client.add_event_handler(
        move |e: AnySyncTimelineEvent, room: Room, client: Client, actions: Vec<Action>| {
            let (on, rules) = (std::sync::Arc::clone(&messages), rules.clone());
            async move {
                if u64::from(e.origin_server_ts().0) < since {
                    return;
                }
                if let Some(a) = message(&e, &room, &client, &actions, &rules).await {
                    on(a);
                }
            }
        },
    );
    client
        .register_notification_handler(move |n: Notification, room: Room, client: Client| {
            let on = std::sync::Arc::clone(&on);
            async move {
                if let Some(a) = invitation(&n, &room, &client).await {
                    on(a);
                }
            }
        })
        .await;
    Ok(())
}

async fn message(
    e: &AnySyncTimelineEvent,
    room: &Room,
    client: &Client,
    actions: &[Action],
    rules: &NotificationSettings,
) -> Option<Alert> {
    let what = new_message(e)?;
    let sender = e.sender();
    if client.user_id() == Some(sender) || client.is_user_ignored(sender).await {
        return None;
    }
    let ruled = actions.iter().any(Action::should_notify);
    if !ruled {
        let mode = rules.get_user_defined_room_notification_mode(room.room_id());
        // Stumm oder nur Erwähnungen: Das ist für diesen Raum so gewählt.
        if !matches!(mode.await, None | Some(RoomNotificationMode::AllMessages)) {
            return None;
        }
    }
    let place = match room.is_dm() {
        true => None,
        false => {
            let n = room.display_name().await.ok();
            n.map(|n| text::name(&n.to_string()))
        }
    };
    Some(Alert {
        room: room.room_id().to_string(),
        place,
        sender: name(room, sender.to_owned()).await,
        what,
        ruled,
    })
}

async fn invitation(n: &Notification, room: &Room, client: &Client) -> Option<Alert> {
    let Event::Stripped(e) = &n.event else {
        return None;
    };
    let AnyStrippedStateEvent::RoomMember(m) = e.deserialize().ok()? else {
        return None;
    };
    if m.content.membership != MembershipState::Invite
        || client.user_id() == Some(&*m.sender)
        || client.is_user_ignored(&m.sender).await
    {
        return None;
    }
    Some(Alert {
        room: room.room_id().to_string(),
        place: None,
        // Namen Unbekannter wären frei erfunden: die Adresse.
        sender: m.sender.to_string(),
        what: What::Invitation,
        ruled: n.actions.iter().any(Action::should_notify),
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
