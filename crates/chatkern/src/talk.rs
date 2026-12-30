//! Antworten, Reaktionen, Bearbeiten, Löschen und Tippanzeige (#215,
//! Schritt 6).

use std::collections::HashSet;
use std::sync::Mutex;

use futures_util::StreamExt;
use matrix_sdk::room::edit::EditedContent;
use matrix_sdk::ruma::events::room::message::{
    EmoteMessageEventContent, MessageType, RoomMessageEventContentWithoutRelation,
};
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedUserId};
use matrix_sdk_ui::timeline::{EventTimelineItem, InReplyToDetails, TimelineDetails, TimelineItem};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc};

use crate::timeline::{Person, Timeline, person, summary};
use crate::{Chat, Error, Result, text};

/// So viele Reaktionen je Nachricht zeigt die App; Fremde können beliebig viele
/// senden.
const MAX_REACTIONS: usize = 20;
/// So viele Personen nennt sie je Reaktion.
const MAX_PEOPLE: usize = 20;
/// Zeichen einer Reaktion. Emojis können aus mehreren bestehen.
const MAX_KEY: usize = 24;
/// Bytes einer Reaktion; längere sind keine und erscheinen nicht.
const MAX_RAW: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reaction {
    /// Wie der Absender sie schrieb, nur zum Unterscheiden und für
    /// [`Timeline::react`]. Verschiedene können gleich aussehen.
    pub id: String,
    /// Für die Anzeige.
    pub key: String,
    pub count: usize,
    /// Ich habe so reagiert.
    pub own: bool,
    /// Matrix-Adressen, höchstens [`MAX_PEOPLE`].
    pub people: Vec<String>,
}

/// Beantwortete Nachricht. Name und Text fehlen, solange sie nicht geladen ist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Quote {
    pub event: String,
    pub name: Option<String>,
    pub text: Option<String>,
}

/// Anzeige einer Reaktion: kurz und ohne unsichtbare Steuerzeichen.
fn shown(key: &str) -> String {
    let t = text::name(key);
    match t.char_indices().nth(MAX_KEY) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t,
    }
}

pub(crate) fn reactions(e: &EventTimelineItem, me: &str) -> Vec<Reaction> {
    let all = e.reactions().iter().map(|(key, by)| {
        let people = by.keys().take(MAX_PEOPLE).map(|u| u.to_string());
        let own = by.keys().any(|u| u == me);
        (key.as_str(), by.len(), own, people.collect())
    });
    listed(all)
}

fn listed<'a>(all: impl Iterator<Item = (&'a str, usize, bool, Vec<String>)>) -> Vec<Reaction> {
    all.filter(|(id, ..)| id.len() <= MAX_RAW)
        .map(|(id, count, own, people)| Reaction {
            id: id.to_owned(),
            key: shown(id),
            count,
            own,
            people,
        })
        .filter(|r| !r.key.is_empty())
        .take(MAX_REACTIONS)
        .collect()
}

/// Welche Reaktion gesetzt oder zurückgenommen wird: eine vorhandene genau so,
/// wie sie dasteht, sonst eine neue ohne versteckte Zeichen.
fn wanted<'a>(mut known: impl Iterator<Item = &'a String>, id: &str) -> Option<String> {
    let new = || !id.is_empty() && shown(id) == id;
    (known.any(|k| k == id) || new()).then(|| id.to_owned())
}

/// In einem Thread nennt jede Nachricht die vorige als beantwortet, für Apps
/// ohne Threads. Eine echte Antwort ist das nur ohne `is_falling_back`.
fn replied(e: &EventTimelineItem) -> Option<InReplyToDetails> {
    #[derive(serde::Deserialize)]
    struct Relation {
        #[serde(default)]
        is_falling_back: bool,
    }
    #[derive(serde::Deserialize)]
    struct Content {
        #[serde(rename = "m.relates_to")]
        relation: Relation,
    }
    let r = e.content().in_reply_to()?;
    if e.content().thread_root().is_some() {
        // Noch nicht beim Server: Das Zitat erscheint mit der Bestätigung.
        let c = e.original_json()?.get_field::<Content>("content");
        if c.ok()??.relation.is_falling_back {
            return None;
        }
    }
    Some(r)
}

pub(crate) fn quote(e: &EventTimelineItem) -> Option<Quote> {
    let r = replied(e)?;
    let (name, body) = match &r.event {
        TimelineDetails::Ready(e) => {
            let who = person(&e.sender, &e.sender_profile);
            (Some(who.name), summary(&e.content))
        }
        _ => (None, None),
    };
    Some(Quote {
        event: r.event_id.to_string(),
        name,
        text: body.map(|t| text::preview(&t)),
    })
}

/// Sammelt zitierte Nachrichten, die noch fehlen, und lädt sie der Reihe nach.
pub(crate) struct Quotes {
    known: Mutex<HashSet<OwnedEventId>>,
    ask: mpsc::UnboundedSender<OwnedEventId>,
}

impl Quotes {
    pub(crate) fn new() -> (Quotes, mpsc::UnboundedReceiver<OwnedEventId>) {
        let (ask, asked) = mpsc::unbounded_channel();
        let known = Mutex::default();
        (Quotes { known, ask }, asked)
    }

    pub(crate) fn note(&self, i: &TimelineItem) {
        let Some(e) = i.as_event() else { return };
        let Some(r) = replied(e) else { return };
        // Angestoßen wird das Laden bei der Antwort, nicht beim Zitat.
        let (TimelineDetails::Unavailable, Some(id)) = (&r.event, e.event_id()) else {
            return;
        };
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if known.insert(id.to_owned()) {
            let _ = self.ask.send(id.to_owned());
        }
    }
}

impl Timeline {
    pub(crate) async fn load_quotes(&self, mut asked: mpsc::UnboundedReceiver<OwnedEventId>) {
        while let Some(id) = asked.recv().await {
            let load: crate::Boxed<'_, _> = Box::pin(self.inner.fetch_details_for_event(&id));
            // Ohne Zitat bleibt die Antwort lesbar.
            let _ = load.await;
        }
    }

    /// Antwortet auf eine Nachricht.
    pub async fn reply(&self, chat: &Chat, to: &str, body: &str) -> Result<()> {
        chat.check()?;
        let to = EventId::parse(to).map_err(|_| Error::NoMessage)?;
        let Some((text, mentions)) = self.compose(body).await? else {
            return Ok(());
        };
        let content = RoomMessageEventContentWithoutRelation::new(MessageType::Text(text));
        let content = content.add_mentions(mentions);
        let send: crate::Boxed<'_, _> = Box::pin(self.inner.send_reply(content, to));
        chat.bound(send).await?.map_err(|_| Error::Send)?;
        chat.check()
    }

    /// Ersetzt den Text einer eigenen Nachricht oder die Bildunterschrift.
    /// Andere sehen, dass sie bearbeitet ist; der alte Text bleibt beim Server.
    pub async fn edit(&self, chat: &Chat, key: &str, body: &str) -> Result<()> {
        chat.check()?;
        let e = self.event(key).await?;
        if !editable(&e) {
            return Err(Error::Change);
        }
        let old = e.content().as_message().ok_or(Error::Change)?;
        let new = self.compose(body).await?;
        let new = match (old.msgtype(), new) {
            (MessageType::Text(_), Some((t, m))) => EditedContent::RoomMessage(
                RoomMessageEventContentWithoutRelation::new(MessageType::Text(t)).add_mentions(m),
            ),
            (MessageType::Emote(_), Some((t, m))) => {
                let mut c = EmoteMessageEventContent::plain(t.body);
                c.formatted = t.formatted;
                EditedContent::RoomMessage(
                    RoomMessageEventContentWithoutRelation::new(MessageType::Emote(c))
                        .add_mentions(m),
                )
            }
            // Leerer Text löscht keine Nachricht; dafür gibt es `delete`.
            (MessageType::Text(_) | MessageType::Emote(_), None) => return Err(Error::Change),
            (_, new) => {
                let (caption, mentions) = new.unzip();
                EditedContent::MediaCaption {
                    formatted_caption: caption.as_ref().and_then(|c| c.formatted.clone()),
                    caption: caption.map(|c| c.body),
                    mentions,
                }
            }
        };
        let id = e.identifier();
        let send: crate::Boxed<'_, _> = Box::pin(self.inner.edit(&id, new));
        chat.bound(send).await?.map_err(|_| Error::Change)?;
        chat.check()
    }

    /// Löscht eine Nachricht für alle: eigene oder, mit dem Recht dazu, fremde.
    pub async fn delete(&self, chat: &Chat, key: &str) -> Result<()> {
        chat.check()?;
        let e = self.event(key).await?;
        if !e.is_own() {
            let power = self.room.power_levels_or_default().await;
            if !power.user_can_redact_event_of_other(self.room.own_user_id()) {
                return Err(Error::Change);
            }
        }
        let id = e.identifier();
        let send: crate::Boxed<'_, _> = Box::pin(self.inner.redact(&id, None));
        chat.bound(send).await?.map_err(|_| Error::Change)
    }

    /// Setzt die eigene Reaktion ([`Reaction::id`]) oder nimmt sie zurück.
    pub async fn react(&self, chat: &Chat, key: &str, reaction: &str) -> Result<()> {
        chat.check()?;
        let e = self.event(key).await?;
        let k = wanted(e.reactions().keys(), reaction).ok_or(Error::Change)?;
        let id = e.identifier();
        let send: crate::Boxed<'_, _> = Box::pin(self.inner.toggle_reaction(&id, &k));
        let r = chat.bound(send).await?;
        r.map(|_| ()).map_err(|_| Error::Change)
    }

    /// Sagt den anderen, dass ich schreibe, oder nicht mehr.
    pub async fn typing(&self, chat: &Chat, on: bool) -> Result<()> {
        chat.check()?;
        let r = chat.bound(self.room.typing_notice(on)).await?;
        r.map_err(|_| Error::Connect)
    }

    /// Meldet, wer gerade schreibt (ohne mich), bis der Tresor sperrt oder der
    /// Aufrufer das Future verwirft.
    pub async fn writers(&self, chat: &Chat, on: impl Fn(Vec<Person>)) {
        let (_guard, mut typing) = self.room.subscribe_to_typing_notifications();
        let mut last: Vec<OwnedUserId> = Vec::new();
        loop {
            let now = match typing.recv().await {
                Ok(l) => l,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            };
            if now == last {
                continue;
            }
            let names = futures_util::stream::iter(now.iter().take(MAX_PEOPLE));
            let names = names.then(|id| async move {
                match self.room.get_member_no_sync(id).await {
                    Ok(Some(m)) => Person::new(id, m.display_name(), m.name_ambiguous(), None),
                    _ => Person::new(id, None, false, None),
                }
            });
            let people = names.collect().await;
            last = now;
            if chat.check().is_err() {
                return;
            }
            on(people);
        }
    }
}

/// Lässt sich bearbeiten: eigene, die beim Server sind oder dorthin gehen.
pub(crate) fn editable(e: &EventTimelineItem) -> bool {
    e.is_editable() && e.content().as_message().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaktionen_sind_kurz_und_ohne_steuerzeichen() {
        assert_eq!(shown("👍"), "👍");
        assert_eq!(shown("👩‍👩‍👧‍👦"), "👩‍👩‍👧‍👦");
        assert_eq!(shown("\u{202e}ok"), "ok");
        assert_eq!(shown(&"x".repeat(90)).chars().count(), MAX_KEY + 1);
    }

    /// Verschiedene Reaktionen, die gleich aussehen, bleiben zwei, und ein
    /// Klick trifft die gemeinte.
    #[test]
    fn gleich_aussehende_reaktionen_bleiben_getrennt() {
        let long = |end: &str| format!("{}{end}", "x".repeat(MAX_KEY + 5));
        let keys = [
            "ok".to_owned(),
            "\u{202e}ok".to_owned(),
            long("a"),
            long("b"),
            "\u{202e}".to_owned(),
            "y".repeat(MAX_RAW + 1),
        ];
        let all = keys.iter().map(|k| (k.as_str(), 1, false, Vec::new()));
        let l = listed(all);
        assert_eq!(l.len(), 4);
        assert_eq!((l[0].key.as_str(), l[1].key.as_str()), ("ok", "ok"));
        assert_eq!(l[2].key, l[3].key);
        let ids: HashSet<&str> = l.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids.len(), 4);
        for r in &l {
            assert_eq!(wanted(keys.iter(), &r.id).as_deref(), Some(r.id.as_str()));
        }
        // Neu setzen lässt sich nur, was so auch zu sehen ist.
        assert_eq!(wanted([].iter(), "👍").as_deref(), Some("👍"));
        assert_eq!(wanted([].iter(), "\u{202e}ok"), None);
        assert_eq!(wanted([].iter(), &long("a")), None);
        assert_eq!(wanted([].iter(), ""), None);
    }
}
