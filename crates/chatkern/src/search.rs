//! Suche über den Verlauf auf dem Gerät (#215).
//!
//! Der Homeserver kennt verschlüsselte Inhalte nicht und erhält keine
//! Suchbegriffe. Damit die Suche den gewählten Zeitraum kennt, lädt
//! [`run`] den Verlauf aller Räume im Hintergrund, Neueres zuerst.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chatspeicher::search::{Coverage, MARK, Query};
use futures_util::{Stream, StreamExt};
use matrix_sdk::Room;
use matrix_sdk::encryption::backups::BackupState;
use matrix_sdk::event_cache::RedecryptorReport;
use matrix_sdk::room::RoomMember;
use matrix_sdk::ruma::{OwnedRoomId, RoomId, UserId};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};
use tokio::time::{Instant, timeout_at};

use crate::timeline::Person;
use crate::{Chat, Error, Result, rooms, text};

/// Treffer je Suche.
const HITS: u32 = 100;
/// Nachrichten je Anfrage an den Server.
const PAGE: u16 = 100;
/// So viele Seiten eines Raums am Stück, danach ist der Raum mit dem neuesten
/// Rückstand dran.
const PAGES: usize = 20;
/// Pause zwischen zwei Anfragen, damit der Chat selbst Vorrang hat.
const PAUSE: Duration = Duration::from_millis(300);
/// Pause, während der geöffnete Raum lädt: Die Seiten gehen auch durch seinen
/// Verlauf.
const OPEN_PAUSE: Duration = Duration::from_secs(1);
/// So viele Nachrichten lädt ein Raum höchstens, solange er geöffnet ist; sie
/// bleiben bis zum Verlassen im Arbeitsspeicher.
const OPEN_MAX: usize = 10_000;
/// Pause nach einem Fehler, z. B. ohne Netz oder zu viele Anfragen.
const RETRY: Duration = Duration::from_secs(60);
/// Einträge je Schritt; so lange wartet eine Sperre höchstens.
const BATCH: u32 = 200;
/// Neue Nachrichten sammeln sich kurz, bevor sie in den Index gehen.
const SETTLE: Duration = Duration::from_millis(500);
/// So lange wartet eine Suche höchstens auf Namen vom Server.
const NAMES: Duration = Duration::from_secs(2);
const DAY: u64 = 86_400_000;

/// Zeitraum der Suche.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Range {
    #[default]
    #[serde(rename = "6")]
    HalfYear,
    #[serde(rename = "12")]
    Year,
    #[serde(rename = "all")]
    All,
}

impl Range {
    /// Beginn in Millisekunden; `None`: alles.
    fn since(self) -> Option<u64> {
        let days = match self {
            Range::HalfYear => 183,
            Range::Year => 365,
            Range::All => return None,
        };
        Some(now().saturating_sub(days * DAY))
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Größte Belegung durch den Chat auf dem Gerät.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Limit {
    #[serde(rename = "1")]
    One,
    #[default]
    #[serde(rename = "2")]
    Two,
    #[serde(rename = "5")]
    Five,
    #[serde(rename = "10")]
    Ten,
    #[serde(rename = "all")]
    None,
}

impl Limit {
    /// Belegt der Chat mehr als erlaubt?
    fn exceeded(self, used: u64) -> bool {
        self.bytes().is_some_and(|l| used > l)
    }

    pub(crate) fn bytes(self) -> Option<u64> {
        let gb = match self {
            Limit::One => 1,
            Limit::Two => 2,
            Limit::Five => 5,
            Limit::Ten => 10,
            Limit::None => return None,
        };
        Some(gb * 1_000_000_000)
    }
}

/// Bis hierhin füllt oder leert die App den Speicher, damit sie nicht bei
/// jedem Start aufräumt.
pub(crate) fn goal(limit: u64) -> u64 {
    limit / 10 * 9
}

/// Vorgaben für das Laden im Hintergrund.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub range: Range,
    pub limit: Limit,
    pub paused: bool,
}

/// Stand für die Anzeige.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Alle Räume sind ab hier vollständig (Millisekunden). `None`: noch nicht
    /// bekannt oder bis zum Anfang, siehe `complete`.
    pub since: Option<u64>,
    /// Der gewählte Zeitraum ist vollständig.
    pub complete: bool,
    /// Die Speichergrenze lässt nicht mehr zu.
    pub full: bool,
    /// Der Chat belegt mehr als die Grenze: Was immer bleibt, braucht mehr, oder
    /// seit dem Entsperren kam viel dazu.
    pub over: bool,
    /// Das Aufräumen beim Entsperren kam nicht bis zum Ziel: Was immer bleibt,
    /// belegt mehr.
    pub tight: bool,
    /// Belegter Platz in Bytes.
    pub used: u64,
    /// Nachrichten im Zeitraum, für die der Schlüssel fehlt.
    pub unreadable: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub event: String,
    pub room: String,
    pub sender: Person,
    pub time: u64,
    /// Ausschnitt in Stücken; `true`: Fundstelle.
    pub parts: Vec<(String, bool)>,
}

/// Durchsucht die beigetretenen Räume oder nur `room`.
pub async fn find(
    chat: &Chat,
    text: &str,
    range: Range,
    room: Option<&str>,
    sender: Option<&str>,
) -> Result<Vec<Hit>> {
    let client = chat.client()?;
    let rooms = match room {
        Some(r) => vec![rooms::joined(chat, r)?.room_id().to_string()],
        None => joined(chat)?.iter().map(ToString::to_string).collect(),
    };
    let query = Query {
        text: text.to_owned(),
        rooms,
        sender: sender.map(str::to_owned),
        since: range.since(),
        ignore: rooms::blocked(chat).await?,
        limit: HITS,
    };
    let found = chat.search.find(query).await.map_err(|_| Error::Store)?;
    let names = Instant::now() + NAMES;
    let mut people: HashMap<(String, String), Person> = HashMap::new();
    let mut hits = Vec::with_capacity(found.len());
    for h in found {
        let who = (h.room.clone(), h.sender.clone());
        if !people.contains_key(&who) {
            let Ok(id) = UserId::parse(&h.sender) else {
                continue;
            };
            let room = RoomId::parse(&h.room).ok();
            let member = match room.and_then(|r| client.get_room(&r)) {
                Some(r) => member(&r, &id, names).await,
                None => None,
            };
            let p = match &member {
                Some(m) => Person::new(
                    &id,
                    m.display_name(),
                    m.name_ambiguous(),
                    m.avatar_url().map(ToString::to_string),
                ),
                None => Person::new(&id, None, false, None),
            };
            people.insert(who.clone(), p);
        }
        hits.push(Hit {
            sender: people[&who].clone(),
            event: h.event,
            room: h.room,
            time: h.time,
            parts: parts(&h.snippet),
        });
    }
    chat.check()?;
    Ok(hits)
}

/// Mitglied mit Namen und Bild. Fehlt es auf dem Gerät, liefert der Server
/// die Mitglieder des Raums; `until` begrenzt das Warten darauf.
async fn member(room: &Room, id: &UserId, until: Instant) -> Option<RoomMember> {
    if let Ok(Some(m)) = room.get_member_no_sync(id).await {
        return Some(m);
    }
    let load: crate::Boxed<'_, _> = Box::pin(room.get_member(id));
    timeout_at(until, load).await.ok()?.ok()?
}

fn parts(snippet: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut hit = false;
    for part in snippet.split_inclusive([MARK.0, MARK.1]) {
        let end = part.chars().last().filter(|c| [MARK.0, MARK.1].contains(c));
        let t = text::piece(part.trim_end_matches([MARK.0, MARK.1]));
        if !t.is_empty() {
            out.push((t, hit));
        }
        if let Some(c) = end {
            hit = c == MARK.0;
        }
    }
    out
}

fn joined(chat: &Chat) -> Result<Vec<OwnedRoomId>> {
    let mut rooms = chat.client()?.joined_rooms();
    rooms.sort_by_key(|r| std::cmp::Reverse(r.recency_stamp()));
    Ok(rooms.iter().map(|r| r.room_id().to_owned()).collect())
}

/// Hält den Index aktuell und lädt fehlenden Verlauf nach, bis der Tresor
/// sperrt.
pub async fn run(chat: &Chat, plan: watch::Receiver<Plan>, on: impl Fn(Progress)) {
    let Ok(client) = chat.client() else { return };
    let Some(cache) = client.event_cache() else {
        return;
    };
    let last = Mutex::new(None);
    // Nur Änderungen melden.
    let report = |p: Progress| {
        let mut l = last.lock().unwrap_or_else(|e| e.into_inner());
        if *l != Some(p) {
            *l = Some(p);
            on(p);
        }
    };
    // Nach einem Fehler des Speichers, z. B. bei voller Platte, geht es später
    // weiter, solange der Tresor offen ist.
    while chat.check().is_ok() {
        let news = cache.subscribe_to_room_generic_updates();
        let keys_used = cache.subscribe_to_decryption_reports();
        let since = plan.borrow().range.since().unwrap_or(0);
        if chat.search.window(since).await.is_ok() {
            tokio::select! {
                _ = follow(chat, news, keys_used) => {}
                _ = load(chat, plan.clone(), &report) => {}
                _ = keys(chat) => {}
            }
        }
        let _ = chat.bound(tokio::time::sleep(RETRY)).await;
    }
}

/// Was der Chat jetzt belegt, in Bytes. [`Progress::used`] kann dagegen
/// veraltet sein.
pub async fn used(chat: &Chat) -> Result<u64> {
    chat.search.used().await.map_err(|_| Error::Locked)
}

/// Belegt der Chat jetzt mehr als `limit`? Lässt sich das nicht messen, ist es
/// ein Fehler.
pub async fn exceeds(chat: &Chat, limit: Limit) -> Result<bool> {
    match limit.bytes() {
        Some(l) => chat.search.exceeds(l).await.map_err(|_| Error::Store),
        None => Ok(false),
    }
}

/// Trägt Neues in den Index ein.
async fn follow<T: Clone, E>(
    chat: &Chat,
    mut news: broadcast::Receiver<T>,
    decrypted: impl Stream<Item = std::result::Result<RedecryptorReport, E>>,
) -> Result<()> {
    let mut decrypted = std::pin::pin!(decrypted);
    loop {
        while chat.search.index(BATCH).await.map_err(|_| Error::Locked)? {
            tokio::task::yield_now().await;
        }
        tokio::select! {
            n = news.recv() => if matches!(n, Err(broadcast::error::RecvError::Closed)) {
                return Ok(());
            },
            // Nachträglich entschlüsselte Nachrichten, die nur gespeichert
            // sind, meldet das SDK allein hier.
            Some(_) = decrypted.next() => {}
            // Auch ohne Meldung gelegentlich nachsehen.
            _ = tokio::time::sleep(RETRY) => {}
        }
        tokio::time::sleep(SETTLE).await;
        chat.check()?;
    }
}

/// Holt fehlende Schlüssel aus der Sicherung, sobald das Gerät sie lesen darf.
/// Das SDK fragt von sich aus nur für Nachrichten im Arbeitsspeicher; der
/// übrige Verlauf auf dem Gerät bliebe sonst nach dem Bestätigen unlesbar. Mit
/// den Schlüsseln entschlüsselt es auch die gespeicherten Nachrichten.
async fn keys(chat: &Chat) -> Result<()> {
    let backups = chat.client()?.encryption().backups();
    let mut states = Box::pin(backups.state_stream());
    // Räume, deren Schlüssel seit dem Einschalten der Sicherung geholt sind.
    let mut done: HashSet<OwnedRoomId> = HashSet::new();
    loop {
        chat.check()?;
        if backups.state() == BackupState::Enabled {
            let bad = chat.search.unreadable_rooms().await;
            let bad: HashSet<_> = bad.map_err(|_| Error::Locked)?.into_iter().collect();
            for room in joined(chat)? {
                if done.contains(&room) || !bad.contains(room.as_str()) {
                    continue;
                }
                let get: crate::Boxed<'_, _> = Box::pin(backups.download_room_keys_for_room(&room));
                // Ohne Netz geht es nach der Pause weiter.
                if chat.bound(get).await?.is_err() {
                    break;
                }
                done.insert(room);
            }
        } else {
            done.clear();
        }
        tokio::select! {
            _ = tokio::time::sleep(RETRY) => {}
            Some(_) = states.next() => {}
        }
    }
}

/// Lädt den Verlauf bis zum Beginn des Zeitraums.
async fn load(chat: &Chat, mut plan: watch::Receiver<Plan>, on: &impl Fn(Progress)) -> Result<()> {
    // Räume, deren Anfang erreicht ist, auch ohne eine einzige Nachricht.
    let mut ended: HashSet<OwnedRoomId> = HashSet::new();
    // Der geöffnete Raum und was er seitdem geladen hat.
    let mut opened: (Option<OwnedRoomId>, usize) = (None, 0);
    loop {
        chat.check()?;
        let p = *plan.borrow_and_update();
        let since = p.range.since().unwrap_or(0);
        // Der Index wächst und schrumpft mit dem Zeitraum.
        let w = chat.search.window(since).await;
        w.map_err(|_| Error::Locked)?;
        let mut gaps = Vec::new();
        let mut from = 0;
        for room in joined(chat)? {
            let c = chat.search.coverage(&room).await;
            let t = match c.map_err(|_| Error::Locked)? {
                Coverage::All => continue,
                _ if ended.contains(&room) => continue,
                Coverage::Nothing => u64::MAX,
                Coverage::Since(t) => t,
            };
            from = from.max(t);
            if t > since {
                gaps.push((t, room));
            }
        }
        let used = chat.search.used().await.map_err(|_| Error::Locked)?;
        let full = p.limit.bytes().is_some_and(|l| used >= goal(l));
        let all = joined(chat)?.iter().map(ToString::to_string).collect();
        let unreadable = chat.search.unreadable(all, p.range.since()).await;
        on(Progress {
            since: (from != 0 && from != u64::MAX).then_some(from),
            complete: gaps.is_empty(),
            full: full && !gaps.is_empty(),
            over: p.limit.exceeded(used),
            tight: chat.tight && full,
            used,
            unreadable: unreadable.map_err(|_| Error::Locked)?,
        });
        // Der geöffnete Raum kommt zuletzt und in kleinen Schritten. Seine
        // Anzeige hält [`crate::timeline`] dabei unverändert.
        let open = chat.focus.borrow().clone();
        if opened.0 != open {
            opened = (open.clone(), 0);
        }
        gaps.sort();
        let others = gaps.iter().rev().map(|(_, r)| r);
        let next = others.clone().find(|r| Some(*r) != open.as_ref());
        let own = others.clone().next().filter(|_| opened.1 < OPEN_MAX);
        let wait = match next.or(own).filter(|_| !p.paused && !full) {
            Some(room) => {
                let small = next.is_none();
                match pages(chat, room, since, &plan, small).await {
                    Ok((end, loaded)) => {
                        if end {
                            ended.insert(room.clone());
                        }
                        if small {
                            opened.1 += loaded;
                            OPEN_PAUSE
                        } else {
                            PAUSE
                        }
                    }
                    Err(_) => RETRY,
                }
            }
            None => RETRY,
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            Ok(()) = plan.changed() => {}
        }
    }
}

/// Lädt einige Seiten eines Raums, mit `small` nur eine. Liefert, ob der Anfang
/// erreicht ist, und die Zahl der geladenen Nachrichten.
async fn pages(
    chat: &Chat,
    room: &RoomId,
    since: u64,
    plan: &watch::Receiver<Plan>,
    small: bool,
) -> Result<(bool, usize)> {
    let cache = chat.client()?.event_cache().ok_or(Error::Store)?;
    let (cache, _tasks) = cache.room(room).await.map_err(|_| Error::Store)?;
    // Mit dem letzten Abonnenten verwirft das SDK die alten Seiten wieder aus
    // dem Arbeitsspeicher.
    let _keep = cache.subscribe().await.map_err(|_| Error::Store)?;
    let (mut asked, mut loaded) = (0, 0);
    while asked < PAGES {
        let load: crate::Boxed<'_, _> =
            Box::pin(async { cache.pagination().run_backwards_once(PAGE).await });
        let got = load.await.map_err(|_| Error::Older)?;
        loaded += got.events.len();
        if got.reached_start {
            return Ok((true, loaded));
        }
        chat.check()?;
        if got.from_network {
            asked += 1;
            let c = chat.search.coverage(room).await;
            if matches!(c.map_err(|_| Error::Locked)?, Coverage::Since(t) if t <= since) {
                break;
            }
            tokio::time::sleep(PAUSE).await;
        }
        if small || plan.has_changed().unwrap_or(true) {
            break;
        }
    }
    Ok((false, loaded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ausschnitt_in_stuecken() {
        let p = |s: &str, b: bool| (s.to_owned(), b);
        assert_eq!(
            parts("vor \u{2}Fund\u{3} und \u{2}Fund\u{3}"),
            [
                p("vor ", false),
                p("Fund", true),
                p(" und ", false),
                p("Fund", true)
            ]
        );
        assert_eq!(parts(""), []);
    }

    #[test]
    fn zeitraum_und_grenze() {
        assert_eq!(Range::All.since(), None);
        assert!(Range::HalfYear.since() > Range::Year.since());
        assert_eq!(serde_json::to_string(&Range::default()).unwrap(), "\"6\"");
        assert_eq!(serde_json::to_string(&Limit::default()).unwrap(), "\"2\"");
        assert_eq!(Limit::Two.bytes(), Some(2_000_000_000));
        assert_eq!(Limit::None.bytes(), None);
    }
}
