//! Verlauf eines Raums: Nachrichten lesen, nachladen, senden.
//!
//! Die Oberfläche erhält Text und bekannte Elemente, nie HTML. Von Dateien
//! erhält sie Angaben; Inhalte lädt [`crate::files`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eyeball_im::Vector;
use futures_util::StreamExt;
use matrix_sdk::RoomMemberships;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::events::Mentions;
use matrix_sdk::ruma::events::receipt::ReceiptThread;
use matrix_sdk::ruma::events::room::message::{
    FormattedBody, MessageFormat, MessageType, RoomMessageEventContent, TextMessageEventContent,
};
use matrix_sdk::ruma::html::{HtmlSanitizerMode, RemoveReplyFallback};
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedUserId, UserId};
use matrix_sdk::store::QueueWedgeError;
use matrix_sdk_base::crypto::{OlmError, SessionRecipientCollectionError};
use matrix_sdk_ui::timeline::{
    self as ui, AnyOtherStateEventContentChange as State, EventSendState, EventTimelineItem,
    MembershipChange, MsgLikeKind, Profile, RoomExt, SendTarget, TimelineDetails,
    TimelineEventFocusThreadMode, TimelineEventShieldState as Shield,
    TimelineEventShieldStateCode as Code, TimelineFocus, TimelineItem, TimelineItemContent,
    TimelineItemKind, TimelineReadReceiptTracking, VirtualTimelineItem,
};
use serde::Serialize;
use tokio::sync::watch;

use crate::files::{self, File};
use crate::format::{self, Node};
use crate::talk::{self, Quote, Quotes, Reaction};
use crate::{Chat, Error, Result, rooms, text};

/// Nachrichten je Nachladen.
const PAGE: u16 = 40;
/// So lange wartet das Nachladen höchstens auf die Anzeige.
const REVEAL: Duration = Duration::from_secs(1);
/// Längste Nachricht, die sich senden lässt; ein Ereignis darf 64 KiB haben,
/// verschlüsselt also etwas weniger.
pub const MAX_SEND: usize = 40_000;
/// Zeichen der Begründung einer Meldung.
const MAX_REASON: usize = 1_000;

/// Wer etwas getan hat. Der Name ist frei wählbar; nur die Adresse ist
/// eindeutig.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
}

impl Person {
    /// `show_id`: Der Name allein reicht nicht, um die Person zu erkennen.
    pub(crate) fn new(
        id: &UserId,
        name: Option<&str>,
        show_id: bool,
        avatar: Option<String>,
    ) -> Person {
        let name = name.map(text::name).filter(|n| !n.is_empty());
        Person {
            id: id.to_string(),
            name: match name {
                Some(n) if show_id => format!("{n} ({id})"),
                Some(n) => n,
                None => id.to_string(),
            },
            avatar,
        }
    }
}

pub(crate) fn person(id: &UserId, p: &TimelineDetails<Profile>) -> Person {
    match p {
        TimelineDetails::Ready(p) => Person::new(
            id,
            p.display_name.as_deref(),
            p.display_name_ambiguous,
            p.avatar_url.as_ref().map(|u| u.to_string()),
        ),
        _ => Person::new(id, None, false, None),
    }
}

/// Ein Eintrag im Verlauf.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Item {
    Message(Box<Message>),
    /// Änderung am Raum, z. B. „Erika ist beigetreten“.
    Info {
        key: String,
        time: u64,
        text: String,
    },
    /// Beginn eines Tages.
    Day {
        key: String,
        time: u64,
    },
    /// Ab hier ungelesen.
    Unread {
        key: String,
    },
    /// Älteres gibt es nicht.
    Start {
        key: String,
    },
    /// Nichts anzuzeigen; der Platz in der Liste bleibt.
    Hidden {
        key: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub key: String,
    /// Kennung beim Server; `None`, solange sie noch nicht dort ist.
    pub event: Option<String>,
    pub sender: Person,
    pub own: bool,
    pub time: u64,
    pub text: String,
    /// Formatierter Inhalt, wenn es mehr als einfachen Text gibt.
    pub content: Option<Vec<Node>>,
    /// Angehängte Datei; `text` ist dann die Bildunterschrift.
    pub file: Option<File>,
    pub style: Style,
    /// Nur bis zu drei Emojis: groß anzeigen.
    pub big: bool,
    pub edited: bool,
    /// Beantwortete Nachricht.
    pub reply: Option<Quote>,
    /// Erste Nachricht des Threads, zu dem sie gehört.
    pub thread: Option<String>,
    /// Antworten im Thread, der mit ihr beginnt.
    pub replies: Option<u32>,
    pub reactions: Vec<Reaction>,
    /// Ich kann sie bearbeiten.
    pub editable: bool,
    pub delivery: Delivery,
    /// Warum die Nachricht nicht gesendet wurde.
    pub error: Option<String>,
    /// Jemand anderes hat sie gelesen (nur eigene Nachrichten).
    pub seen: bool,
    /// Erwähnt mich.
    pub mentioned: bool,
    /// Hinweis zur Verschlüsselung oder Echtheit.
    pub warning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Text,
    /// `/me`: Der Name gehört zum Satz.
    Emote,
    /// Von einem Programm.
    Notice,
    /// Kein Text des Absenders, sondern eine Angabe der App.
    Placeholder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    Sent,
    Sending,
    Failed,
}

/// Änderung an der Liste, in dieser Reihenfolge anzuwenden.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Change {
    Reset {
        items: Vec<Item>,
    },
    /// Ersetzt ab `at` `remove` Einträge durch `items`.
    Splice {
        at: usize,
        remove: usize,
        items: Vec<Item>,
    },
}

/// Wen eine Nachricht in diesem Raum erwähnen kann.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Members {
    /// Eigene Matrix-Adresse.
    pub me: String,
    /// Alle anderen.
    pub people: Vec<Person>,
    /// `@room` benachrichtigt alle; dazu braucht es ein Recht.
    pub everyone: bool,
    /// Ich darf fremde Nachrichten löschen.
    pub redact: bool,
    /// Ich darf Nachrichten anheften.
    pub pin: bool,
}

/// Geöffneter Raum.
pub struct Timeline {
    pub(crate) inner: ui::Timeline,
    pub(crate) room: matrix_sdk::Room,
    /// Neueste gelesene Nachricht, bis [`Timeline::leave`] sie festhält.
    seen: Mutex<Option<OwnedEventId>>,
    /// So viele ältere Nachrichten darf die Anzeige noch dazunehmen.
    credit: watch::Sender<usize>,
    /// Sind ältere geladen, aber nicht zu sehen?
    hidden: watch::Sender<bool>,
    /// Der ganze Raum an seinem Ende.
    live: bool,
}

impl Timeline {
    /// Öffnet das Ende des Verlaufs oder mit `at` die Umgebung einer Nachricht.
    /// Diese lädt der Server; Neues erscheint dort nicht von selbst.
    pub async fn open(chat: &Chat, room: &str, at: Option<&str>) -> Result<Timeline> {
        let focus = match at {
            None => TimelineFocus::Live {
                hide_threaded_events: false,
            },
            Some(id) => TimelineFocus::Event {
                target: EventId::parse(id).map_err(|_| Error::Place)?,
                num_context_events: PAGE,
                thread_mode: TimelineEventFocusThreadMode::Automatic {
                    hide_threaded_events: false,
                },
            },
        };
        Timeline::start(chat, room, focus).await
    }

    /// Öffnet nur den Thread, der mit der Nachricht `root` beginnt. Was hier
    /// hinausgeht, gehört dazu. Seine Nachrichten stehen auch im Raum, und nur
    /// dort gelten sie als gelesen.
    pub async fn thread(chat: &Chat, room: &str, root: &str) -> Result<Timeline> {
        let thread_id = EventId::parse(root).map_err(|_| Error::Place)?;
        Timeline::start(chat, room, TimelineFocus::Thread { thread_id }).await
    }

    async fn start(chat: &Chat, room: &str, focus: TimelineFocus) -> Result<Timeline> {
        let room = rooms::find(chat, room)?;
        let live = matches!(focus, TimelineFocus::Live { .. });
        let build: crate::Boxed<'_, _> = Box::pin(
            RoomExt::timeline_builder(&room)
                .with_focus(focus)
                .track_read_marker_and_receipts(TimelineReadReceiptTracking::MessageLikeEvents)
                .build(),
        );
        let wrong = if live { Error::Store } else { Error::Place };
        let inner = build.await.map_err(|_| wrong)?;
        chat.check()?;
        Ok(Timeline {
            inner,
            room,
            seen: Mutex::default(),
            // Nur einen ganzen Raum lädt auch die Suche.
            credit: watch::Sender::new(if live { 0 } else { usize::MAX }),
            hidden: watch::Sender::new(false),
            live,
        })
    }

    /// Dieser Verlauf ist jetzt der angezeigte: Sein Raum lädt vorrangig. Erst
    /// der Aufrufer weiß, ob inzwischen ein anderer geöffnet wurde.
    pub fn shown(&self, chat: &Chat) {
        let room = self.live.then(|| self.room.room_id().to_owned());
        chat.focus.send_replace(room);
    }

    /// Meldet den geladenen Verlauf und danach jede Änderung, bis der Tresor
    /// sperrt oder der Aufrufer das Future verwirft.
    pub async fn follow(&self, chat: &Chat, on: impl Fn(Vec<Change>)) {
        let (quotes, asked) = Quotes::new();
        // Beide leben bis zum Ende von `changes`.
        futures_util::future::select(
            std::pin::pin!(self.changes(chat, on, quotes)),
            std::pin::pin!(self.load_quotes(asked)),
        )
        .await;
    }

    async fn changes(&self, chat: &Chat, on: impl Fn(Vec<Change>), quotes: Quotes) {
        let me = self.room.own_user_id();
        let item = |i: &TimelineItem| {
            quotes.note(i);
            item(i, me)
        };
        let mut credit = self.credit.subscribe();
        let (mut list, stream) = self.inner.subscribe().await;
        if chat.check().is_err() {
            return;
        }
        on(vec![Change::Reset {
            items: list.iter().map(|i| item(i)).collect(),
        }]);
        let mut window = Window {
            start: 0,
            list: list.clone(),
        };
        let mut stream = std::pin::pin!(stream);
        loop {
            tokio::select! {
                diffs = stream.next() => {
                    let Some(diffs) = diffs else { return };
                    diffs.into_iter().for_each(|d| d.apply(&mut list));
                }
                Ok(()) = credit.changed() => {}
            }
            let left = *credit.borrow_and_update();
            let (splice, more) = window.update(list.clone(), left);
            if more > 0 && left != usize::MAX {
                self.credit.send_if_modified(|c| {
                    *c = c.saturating_sub(more);
                    false
                });
            }
            if chat.check().is_err() {
                return;
            }
            if let Some(Splice { at, remove, items }) = splice {
                let items = items.iter().map(|i| item(i)).collect();
                on(vec![Change::Splice { at, remove, items }]);
            }
            self.hidden.send_replace(window.start > 0);
        }
    }

    /// Lädt ältere Nachrichten. `true`: Der Anfang des Raums ist erreicht.
    pub async fn older(&self, chat: &Chat) -> Result<bool> {
        chat.check()?;
        let grant = |n: usize| {
            self.credit.send_if_modified(|c| {
                *c = n.max(*c);
                true
            })
        };
        // Zuerst zeigen, was die Suche schon geladen hat.
        let mut hidden = self.hidden.subscribe();
        if *hidden.borrow_and_update() {
            grant(PAGE.into());
            let _ = tokio::time::timeout(REVEAL, hidden.changed()).await;
            chat.check()?;
            return Ok(false);
        }
        grant(PAGE.into());
        let load: crate::Boxed<'_, _> = Box::pin(self.inner.paginate_backwards(PAGE));
        let end = load.await.map_err(|_| Error::Older)?;
        chat.check()?;
        if end {
            // Danach kommt nichts mehr dazu, was zu verbergen wäre.
            grant(usize::MAX);
        }
        Ok(end)
    }

    /// Lädt neuere Nachrichten, wenn der Verlauf bei einer Fundstelle geöffnet
    /// ist. `true`: Das Ende ist erreicht.
    pub async fn newer(&self, chat: &Chat) -> Result<bool> {
        chat.check()?;
        let load: crate::Boxed<'_, _> = Box::pin(self.inner.paginate_forwards(PAGE));
        let end = load.await.map_err(|_| Error::Older)?;
        chat.check()?;
        Ok(end)
    }

    /// Lädt die Mitglieder nach, damit Namen und Bilder vollständig sind.
    pub async fn members(&self) {
        let load: crate::Boxed<'_, _> = Box::pin(self.inner.fetch_members());
        load.await;
    }

    /// Stellt eine Nachricht in die Warteschlange; sie erscheint sofort im
    /// Verlauf. Markdown geht formatiert hinaus.
    pub async fn send(&self, chat: &Chat, body: &str) -> Result<()> {
        chat.check()?;
        let Some((text, mentions)) = self.compose(body).await? else {
            return Ok(());
        };
        let content = RoomMessageEventContent::new(MessageType::Text(text));
        let content = content.add_mentions(mentions);
        let send: crate::Boxed<'_, _> = Box::pin(self.inner.send(content.into()));
        send.await.map_err(|_| Error::Send)?;
        chat.check()
    }

    /// Formatiert Eingegebenes und sucht Erwähnungen. `None`: nichts da.
    pub(crate) async fn compose(
        &self,
        body: &str,
    ) -> Result<Option<(TextMessageEventContent, Mentions)>> {
        let body = body.trim_matches(['\n', '\r']);
        if body.trim().is_empty() {
            return Ok(None);
        }
        // Erst messen: Die Suche nach Namen kostet Zeit je Zeichen.
        if body.len() > MAX_SEND {
            return Err(Error::TooLong);
        }
        let names = match body.contains('@') {
            true => self.names().await?,
            false => Vec::new(),
        };
        let out = format::markdown(body, &names).unwrap_or_default();
        if body.len() + out.html.as_ref().map_or(0, String::len) > MAX_SEND {
            return Err(Error::TooLong);
        }
        let content = match out.html {
            Some(html) => TextMessageEventContent::html(body, html),
            None => TextMessageEventContent::plain(body),
        };
        // Immer angeben, auch leer: Sonst suchen ältere Regeln nach Namen im
        // Text.
        let mut mentions = Mentions::with_user_ids(out.users);
        mentions.room = out.room;
        Ok(Some((content, mentions)))
    }

    /// Versucht eine nicht gesendete Nachricht erneut.
    pub async fn retry(&self, chat: &Chat, key: &str) -> Result<()> {
        chat.check()?;
        if let Some(id) = self.unsent(key).await {
            let r = self.inner.retry_send(&id, SendTarget::Event).await;
            r.map_err(|_| Error::Send)?;
        }
        self.room.send_queue().set_enabled(true);
        Ok(())
    }

    /// Verwirft eine nicht gesendete Nachricht.
    pub async fn discard(&self, chat: &Chat, key: &str) -> Result<()> {
        chat.check()?;
        if let Some(id) = self.unsent(key).await {
            let r = self.inner.abort_send(&id, SendTarget::Event).await;
            r.map_err(|_| Error::Send)?;
        }
        // Dahinter wartende Nachrichten gehen jetzt hinaus.
        self.room.send_queue().set_enabled(true);
        Ok(())
    }

    /// Leitet Text oder Datei einer Nachricht weiter, ohne Absender und Zitat.
    pub async fn forward(&self, chat: &Chat, key: &str, to: &matrix_sdk::Room) -> Result<()> {
        chat.check()?;
        let e = self.event(key).await?;
        if e.is_local_echo() {
            return Err(Error::Forward);
        }
        let mut kind = match e.content().as_message() {
            Some(m) => m.msgtype().clone(),
            None => return Err(Error::Forward),
        };
        let (MessageType::Text(_)
        | MessageType::Notice(_)
        | MessageType::Emote(_)
        | MessageType::Image(_)
        | MessageType::File(_)
        | MessageType::Video(_)
        | MessageType::Audio(_)) = &kind
        else {
            return Err(Error::Forward);
        };
        // Nur weitergeben, was die Spezifikation als Formatierung erlaubt. Den
        // Text einer beantworteten Nachricht hat das SDK schon entfernt.
        kind.sanitize(HtmlSanitizerMode::Strict, RemoveReplyFallback::No);
        if rooms::encrypted(to).await? {
            rooms::confirmed(&to.client()).await?;
        }
        let content = RoomMessageEventContent::new(kind);
        let send = to.send_queue();
        let send: crate::Boxed<'_, _> = Box::pin(send.send(content.into()).into_future());
        send.await.map_err(|_| Error::Send)?;
        chat.check()
    }

    /// Adresse des Links `n` einer Nachricht.
    pub async fn link(&self, chat: &Chat, key: &str, n: usize) -> Result<String> {
        chat.check()?;
        let e = self.event(key).await?;
        let nodes = match e.content() {
            TimelineItemContent::MsgLike(m) => formatted(&m.kind),
            _ => None,
        };
        let href = nodes.as_deref().and_then(|l| format::link(l, n));
        href.map(str::to_owned).ok_or(Error::NoMessage)
    }

    pub(crate) async fn event(&self, key: &str) -> Result<EventTimelineItem> {
        let items = self.inner.items().await;
        let found = items.iter().find(|i| i.unique_id().0 == key);
        let e = found.and_then(|i| i.as_event());
        e.cloned().ok_or(Error::NoMessage)
    }

    async fn unsent(&self, key: &str) -> Option<ui::TimelineEventItemId> {
        let items = self.inner.items().await;
        let found = items.iter().find(|i| i.unique_id().0 == key)?;
        let e = found.as_event().filter(|e| e.is_local_echo())?;
        Some(e.identifier())
    }

    /// Mitglieder für die Namensvorschläge, ohne mich.
    pub async fn people(&self, chat: &Chat) -> Result<Members> {
        chat.check()?;
        let me = self.room.own_user_id();
        let list = self.room.members_no_sync(RoomMemberships::ACTIVE).await;
        let list = list.map_err(|_| Error::Store)?;
        chat.check()?;
        let mut people: Vec<Person> = list
            .iter()
            .filter(|m| m.user_id() != me)
            .map(|m| {
                let avatar = m.avatar_url().map(|u| u.to_string());
                Person::new(m.user_id(), m.display_name(), m.name_ambiguous(), avatar)
            })
            .collect();
        people.sort_by_cached_key(|p| p.name.to_lowercase());
        let mine = list.iter().find(|m| m.user_id() == me);
        let can = |f: &dyn Fn(&matrix_sdk::room::RoomMember) -> bool| mine.is_some_and(f);
        Ok(Members {
            me: me.to_string(),
            people,
            everyone: can(&|m| m.can_trigger_room_notification()),
            redact: can(&|m| m.can_redact_other()),
            pin: can(&|m| m.can_pin_or_unpin_event()),
        })
    }

    /// Schreibweisen, die als Erwähnung gelten. Mehrdeutige Namen zählen nicht,
    /// nur ihre Adresse.
    async fn names(&self) -> Result<Vec<(String, Option<OwnedUserId>)>> {
        let list = self.room.members_no_sync(RoomMemberships::ACTIVE).await;
        let list = list.map_err(|_| Error::Store)?;
        let me = self.room.own_user_id();
        let mut names = Vec::new();
        for m in &list {
            let id = m.user_id();
            if id == me {
                if m.can_trigger_room_notification() {
                    names.push(("@room".to_owned(), None));
                }
                continue;
            }
            names.push((id.to_string(), Some(id.to_owned())));
            let name = m.display_name().map(text::name).unwrap_or_default();
            if !name.is_empty() && !m.name_ambiguous() && name != "room" {
                names.push((format!("@{name}"), Some(id.to_owned())));
            }
        }
        Ok(names)
    }

    /// Angefangene Nachricht dieses Raums; sie liegt im Tresor.
    pub async fn draft(&self, chat: &Chat) -> Result<String> {
        let d = self.room.load_composer_draft(None).await;
        chat.check()?;
        Ok(d.map_err(|_| Error::Store)?
            .map(|d| d.plain_text)
            .unwrap_or_default())
    }

    /// Meldet eine fremde Nachricht dem Betreiber des eigenen Servers.
    pub async fn report(&self, chat: &Chat, key: &str, reason: &str) -> Result<()> {
        chat.check()?;
        let e = self.event(key).await?;
        let id = e.event_id().ok_or(Error::NoMessage)?.to_owned();
        let reason: String = reason.trim().chars().take(MAX_REASON).collect();
        let reason = Some(reason).filter(|r| !r.is_empty());
        let r = self.room.report_content(id, reason).await;
        r.map(|_| ()).map_err(|_| Error::Report)
    }

    /// Beim Verlassen des Raums: Bis hierher ist alles gelesen. Erst jetzt,
    /// damit die Marke „Neu“ beim Lesen stehen bleibt.
    pub async fn leave(&self) {
        let id = self.seen.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(id) = id {
            let (kind, all) = (ReceiptType::FullyRead, ReceiptThread::Unthreaded);
            let _ = self.room.send_single_receipt(kind, all, id).await;
        }
    }

    /// Alles gelesen. Die anderen im Raum sehen das.
    pub async fn read(&self, chat: &Chat) -> Result<()> {
        chat.check()?;
        if let Some(id) = self.inner.latest_event_id().await {
            *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
        }
        let r = self.inner.mark_as_read(ReceiptType::Read).await;
        r.map_err(|_| Error::Connect)?;
        if self.room.is_marked_unread() {
            let r = self.room.set_unread_flag(false).await;
            r.map_err(|_| Error::Connect)?;
        }
        Ok(())
    }
}

/// Welcher Teil des geladenen Verlaufs zu sehen ist. Was die Suche im
/// Hintergrund lädt, kommt vorn dazu und bleibt verborgen, bis jemand
/// hochscrollt; sonst wüchse die Anzeige ohne Ende.
#[derive(Default)]
struct Window {
    /// Beginn des Sichtbaren in der ganzen Liste.
    start: usize,
    list: Vector<Arc<TimelineItem>>,
}

impl Window {
    /// Übernimmt die Liste nach einer Änderung und zeigt vorn höchstens
    /// `credit` weitere Nachrichten. Liefert die Änderung des Sichtbaren und
    /// wie viele Nachrichten vorn dazukamen.
    fn update(
        &mut self,
        list: Vector<Arc<TimelineItem>>,
        credit: usize,
    ) -> (Option<Splice>, usize) {
        let (mut start, mut more) = (self.anchor(&list), 0);
        while start > 0 && (more < credit || list[start - 1].as_event().is_none()) {
            start -= 1;
            more += usize::from(list[start].as_event().is_some());
        }
        // Nur Überschriften davor: nichts zu verbergen.
        if list.iter().take(start).all(|i| i.as_event().is_none()) {
            start = 0;
        }
        let old = self.list.iter().skip(self.start);
        let new = list.iter().skip(start);
        let same = |(a, b): &(&Arc<_>, &Arc<_>)| Arc::ptr_eq(a, b);
        let (was, is) = (self.list.len() - self.start, list.len() - start);
        let front = old.clone().zip(new.clone()).take_while(same).count();
        let rest = was.min(is) - front;
        let back = old.rev().zip(new.clone().rev()).take(rest);
        let back = back.take_while(same).count();
        let splice = Splice {
            at: front,
            remove: was - front - back,
            items: new.skip(front).take(is - front - back).cloned().collect(),
        };
        (self.start, self.list) = (start, list);
        let changed = splice.remove > 0 || !splice.items.is_empty();
        (changed.then_some(splice), more)
    }

    /// Stelle der ersten Nachricht in `list`, die schon zu sehen war. Ohne eine
    /// solche beginnt die Anzeige neu und zeigt alles.
    fn anchor(&self, list: &Vector<Arc<TimelineItem>>) -> usize {
        let events = |i: &&Arc<TimelineItem>| i.as_event().is_some();
        let mut shown = self.list.iter().skip(self.start).filter(events);
        let Some(first) = shown.next() else { return 0 };
        let found = list.iter().position(|i| i.unique_id() == first.unique_id());
        found.unwrap_or_else(|| {
            let at: HashMap<_, _> = (list.iter().enumerate())
                .map(|(n, i)| (&i.unique_id().0, n))
                .collect();
            shown
                .find_map(|i| at.get(&i.unique_id().0).copied())
                .unwrap_or(0)
        })
    }
}

/// Ersetzt ab `at` `remove` Einträge durch `items`.
struct Splice {
    at: usize,
    remove: usize,
    items: Vec<Arc<TimelineItem>>,
}

fn item(i: &TimelineItem, me: &UserId) -> Item {
    let key = i.unique_id().0.clone();
    match i.kind() {
        TimelineItemKind::Virtual(VirtualTimelineItem::DateDivider(t)) => Item::Day {
            key,
            time: t.0.into(),
        },
        TimelineItemKind::Virtual(VirtualTimelineItem::ReadMarker) => Item::Unread { key },
        TimelineItemKind::Virtual(VirtualTimelineItem::TimelineStart) => Item::Start { key },
        TimelineItemKind::Event(e) => event(key, e, me),
    }
}

fn event(key: String, e: &EventTimelineItem, me: &UserId) -> Item {
    let time = e.timestamp().0.into();
    let who = person(e.sender(), e.sender_profile());
    let TimelineItemContent::MsgLike(m) = e.content() else {
        return match info(e, &who) {
            Some(text) => Item::Info { key, time, text },
            None => Item::Hidden { key },
        };
    };
    let Some((style, body)) = message(&m.kind) else {
        return Item::Hidden { key };
    };
    let file = files::of(&m.kind).map(|f| f.file);
    let (style, body) = match &file {
        Some(_) => (Style::Text, caption(&m.kind).unwrap_or_default()),
        None => (style, body),
    };
    let (delivery, error) = match e.send_state() {
        None | Some(EventSendState::Sent { .. }) => (Delivery::Sent, None),
        Some(EventSendState::NotSentYet { .. }) => (Delivery::Sending, None),
        Some(EventSendState::SendingFailed { error, .. }) => {
            (Delivery::Failed, Some(why(error).to_owned()))
        }
    };
    let own = e.is_own();
    Item::Message(Box::new(Message {
        key,
        event: e.event_id().map(ToString::to_string),
        own,
        time,
        text: text::body(&body),
        content: formatted(&m.kind),
        big: file.is_none() && style == Style::Text && e.contains_only_emojis(),
        file,
        style,
        edited: matches!(&m.kind, MsgLikeKind::Message(m) if m.is_edited()),
        reply: talk::quote(e),
        thread: m.thread_root.as_ref().map(ToString::to_string),
        replies: m.thread_summary.as_ref().map(|t| t.num_replies),
        reactions: talk::reactions(e, me.as_str()),
        editable: talk::editable(e),
        delivery,
        error,
        seen: own && e.read_receipts().keys().any(|u| u != e.sender()),
        mentioned: !own && e.is_highlighted(),
        warning: warning(e),
        sender: who,
    }))
}

/// Formatierter Inhalt einer Textnachricht.
fn formatted(k: &MsgLikeKind) -> Option<Vec<Node>> {
    let html = |f: &Option<FormattedBody>| {
        f.as_ref()
            .filter(|f| f.format == MessageFormat::Html)
            .map(|f| f.body.clone())
    };
    let MsgLikeKind::Message(m) = k else {
        return None;
    };
    let (body, html) = match m.msgtype() {
        MessageType::Text(t) => (&t.body, html(&t.formatted)),
        MessageType::Emote(t) => (&t.body, html(&t.formatted)),
        MessageType::Notice(t) => (&t.body, html(&t.formatted)),
        MessageType::Image(f) if f.caption().is_some() => (&f.body, html(&f.formatted)),
        MessageType::File(f) if f.caption().is_some() => (&f.body, html(&f.formatted)),
        MessageType::Video(f) if f.caption().is_some() => (&f.body, html(&f.formatted)),
        MessageType::Audio(f) if f.caption().is_some() => (&f.body, html(&f.formatted)),
        _ => return None,
    };
    format::content(body, html.as_deref())
}

/// Bildunterschrift einer Datei.
fn caption(k: &MsgLikeKind) -> Option<String> {
    let MsgLikeKind::Message(m) = k else {
        return None;
    };
    let text = match m.msgtype() {
        MessageType::Image(f) => f.caption(),
        MessageType::File(f) => f.caption(),
        MessageType::Video(f) => f.caption(),
        MessageType::Audio(f) => f.caption(),
        _ => None,
    };
    text.map(str::to_owned)
}

fn hint(s: impl Into<String>) -> (Style, String) {
    (Style::Placeholder, s.into())
}

fn file(what: &str, name: &str) -> (Style, String) {
    hint(format!("{what}: {}", text::name(name)))
}

pub(crate) fn body(t: &MessageType) -> (Style, String) {
    match t {
        MessageType::Text(t) => (Style::Text, t.body.clone()),
        MessageType::Emote(t) => (Style::Emote, t.body.clone()),
        MessageType::Notice(t) => (Style::Notice, t.body.clone()),
        MessageType::ServerNotice(t) => (Style::Notice, t.body.clone()),
        MessageType::Image(f) => file("Bild", f.filename()),
        MessageType::Video(f) => file("Video", f.filename()),
        MessageType::Audio(f) => file("Ton", f.filename()),
        MessageType::File(f) => file("Datei", f.filename()),
        MessageType::Location(_) => hint("Standort"),
        MessageType::VerificationRequest(_) => hint("Anfrage zur Bestätigung"),
        _ => hint("Nachricht, die diese Version nicht anzeigen kann"),
    }
}

/// Text einer Nachricht. `None`: nichts, was sich anzeigen ließe.
fn message(k: &MsgLikeKind) -> Option<(Style, String)> {
    Some(match k {
        MsgLikeKind::Message(m) => body(m.msgtype()),
        MsgLikeKind::Sticker(s) => file("Sticker", &s.content().body),
        MsgLikeKind::Poll(p) => file("Umfrage", &p.fallback_text().unwrap_or_default()),
        MsgLikeKind::Redacted => hint("Nachricht gelöscht"),
        MsgLikeKind::UnableToDecrypt(_) => hint("Nicht lesbar: Diesem Gerät fehlt der Schlüssel."),
        MsgLikeKind::LiveLocation(_) => hint("Standort"),
        MsgLikeKind::Other(_) => return None,
    })
}

/// Vorschau für Raumliste und Zitate.
pub(crate) fn summary(c: &TimelineItemContent) -> Option<String> {
    match c {
        TimelineItemContent::MsgLike(m) => message(&m.kind).map(|(_, t)| t),
        TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
            Some("Anruf".into())
        }
        _ => None,
    }
}

/// Änderungen am Raum, die für das Verständnis des Verlaufs wichtig sind.
fn info(e: &EventTimelineItem, who: &Person) -> Option<String> {
    let by = &who.name;
    Some(match e.content() {
        TimelineItemContent::MembershipChange(c) => {
            let name = c.display_name();
            let whom = Person::new(c.user_id(), name.as_deref(), false, None).name;
            match c.change()? {
                MembershipChange::Joined | MembershipChange::InvitationAccepted => {
                    format!("{whom} ist beigetreten")
                }
                MembershipChange::Left => format!("{whom} hat den Raum verlassen"),
                MembershipChange::Invited | MembershipChange::KnockAccepted => {
                    format!("{by} hat {whom} eingeladen")
                }
                MembershipChange::InvitationRejected => {
                    format!("{whom} hat die Einladung abgelehnt")
                }
                MembershipChange::InvitationRevoked => {
                    format!("{by} hat die Einladung an {whom} zurückgezogen")
                }
                MembershipChange::Kicked => format!("{by} hat {whom} entfernt"),
                MembershipChange::Banned | MembershipChange::KickedAndBanned => {
                    format!("{by} hat {whom} ausgeschlossen")
                }
                MembershipChange::Unbanned => {
                    format!("{by} hat den Ausschluss von {whom} aufgehoben")
                }
                _ => return None,
            }
        }
        TimelineItemContent::OtherState(s) => match s.content() {
            State::RoomCreate(_) => format!("{by} hat den Raum erstellt"),
            State::RoomEncryption(_) => {
                format!("{by} hat die Ende-zu-Ende-Verschlüsselung eingeschaltet")
            }
            State::RoomName(_) => format!("{by} hat den Namen des Raums geändert"),
            State::RoomTopic(_) => format!("{by} hat das Thema des Raums geändert"),
            State::RoomTombstone(_) => "Der Raum wurde durch einen neuen ersetzt".into(),
            _ => return None,
        },
        TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
            format!("{by} hat einen Anruf gestartet")
        }
        _ => return None,
    })
}

/// Hinweise, die ohne eigene Prüfung zählen: Klartext in einem verschlüsselten
/// Raum, gefälschte Absender, unbestätigte Geräte.
fn warning(e: &EventTimelineItem) -> Option<String> {
    let (Shield::Red { code } | Shield::Grey { code }) = e.get_shield(false) else {
        return None;
    };
    let t = match code {
        Code::SentInClear => "Nicht verschlüsselt",
        Code::MismatchedSender => "Der Absender passt nicht zum Schlüssel der Nachricht",
        Code::VerificationViolation => "Die bestätigte Identität des Absenders hat sich geändert",
        Code::UnsignedDevice => "Von einem Gerät, das der Absender nicht bestätigt hat",
        Code::UnknownDevice => "Von einem unbekannten oder gelöschten Gerät",
        // Gilt für jede nachgeladene Nachricht aus einer Sicherung.
        Code::AuthenticityNotGuaranteed | Code::UnverifiedIdentity => return None,
    };
    Some(t.into())
}

/// Grund, warum eine Nachricht nicht hinausging. Ohne Namen und Adressen.
fn why(e: &matrix_sdk::Error) -> &'static str {
    use SessionRecipientCollectionError as Recipients;
    const CONFIRM: &str = "Dieses Gerät ist noch nicht bestätigt. In verschlüsselten Räumen kann es deshalb nicht senden.";
    const CHANGED: &str =
        "Die bestätigte Identität eines Mitglieds hat sich geändert. Das Senden ist angehalten.";
    const DEVICE: &str = "Ein bestätigtes Mitglied nutzt ein Gerät, das es nicht bestätigt hat.";
    const OTHER: &str = "Der Matrix-Server hat die Nachricht abgelehnt.";
    match e {
        matrix_sdk::Error::OlmError(e) => match &**e {
            OlmError::SessionRecipientCollectionError(e) => match e {
                Recipients::CrossSigningNotSetup | Recipients::SendingFromUnverifiedDevice => {
                    CONFIRM
                }
                Recipients::VerifiedUserChangedIdentity(_) => CHANGED,
                Recipients::VerifiedUserHasUnsignedDevice(_) => DEVICE,
            },
            _ => "Die Nachricht ließ sich nicht verschlüsseln.",
        },
        matrix_sdk::Error::SendQueueWedgeError(e) => match &**e {
            QueueWedgeError::CrossVerificationRequired => CONFIRM,
            QueueWedgeError::IdentityViolations { .. } => CHANGED,
            QueueWedgeError::InsecureDevices { .. } => DEVICE,
            _ => OTHER,
        },
        e if e.client_api_error_kind().is_some() => OTHER,
        _ => "Keine Verbindung zum Matrix-Server. Die App versucht es erneut.",
    }
}
