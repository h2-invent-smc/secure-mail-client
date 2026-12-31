//! Suche über den gespeicherten Verlauf und Speichergrenze (#215).
//!
//! Der Index folgt dem Verlauf über eine Warteschlange, die Trigger füllen
//! (`crates/tresor/src/chat_search.sql`). So findet die Suche auch Nachrichten,
//! deren Schlüssel erst später kommt, und keine gelöschten.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use matrix_sdk_base::deserialized_responses::TimelineEvent;
use matrix_sdk_base::linked_chunk::LinkedChunkId;
use ruma::RoomId;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use tresor::Vault;

use crate::db::Db;
use crate::error::Result;
use crate::utils::map_interact_err;

/// Wörter je Suche und Zeichen je Wort.
const MAX_TERMS: usize = 16;
const MAX_TERM: usize = 64;
/// Zurückgegebene Seiten je Schritt beim Verkleinern der Datei.
const VACUUM: u32 = 2_000;
/// Dateien je Schritt beim Aufräumen.
const MEDIA: u32 = 20;
/// Entfernte Einträge und Ereignisse je Schritt; so lange wartet eine Sperre
/// höchstens.
const PRUNE: u32 = 1_000;
/// Seiten je Schritt beim Zusammenfassen des Index.
const MERGE: i32 = 500;
/// Der Index beginnt an einer Tagesgrenze, damit er nicht laufend wandert.
const DAY: u64 = 86_400_000;
/// Ab diesem Zeitpunkt ist der Index vollständig oder vorgemerkt. Ohne
/// Eintrag: alles.
const FLOOR: &str = "smc_search_floor";

/// Marken um Fundstellen in [`Hit::snippet`].
pub const MARK: (char, char) = ('\u{2}', '\u{3}');

/// Suchindex und Größe der Chat-Datenbank, gebunden an eine Chat-Sitzung.
#[derive(Clone)]
pub struct Search {
    db: Db,
    window: Arc<Mutex<Window>>,
}

/// Stand von [`Search::window`].
#[derive(Default)]
struct Window {
    /// Älteres nimmt der Index nicht auf.
    floor: Option<u64>,
    /// Für `floor` ist alles entfernt und vorgemerkt.
    done: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub text: String,
    /// Räume, in denen gesucht wird.
    pub rooms: Vec<String>,
    pub sender: Option<String>,
    /// Nur Nachrichten ab diesem Zeitpunkt (Millisekunden).
    pub since: Option<u64>,
    /// Absender, deren Nachrichten nicht erscheinen.
    pub ignore: Vec<String>,
    pub limit: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub event: String,
    pub room: String,
    pub sender: String,
    pub time: u64,
    /// Ausschnitt mit [`MARK`] um die Fundstellen.
    pub snippet: String,
}

/// Wie weit der Verlauf eines Raums ohne Lücke gespeichert ist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// Noch nichts gespeichert.
    Nothing,
    /// Vollständig ab diesem Zeitpunkt (Millisekunden).
    Since(u64),
    /// Vollständig bis zum Anfang des Raums.
    All,
}

impl Search {
    pub fn open(vault: Arc<Vault>, session: u64) -> Self {
        Search {
            db: Db::new(vault, session),
            window: Arc::default(),
        }
    }

    async fn run<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        self.db
            .read()?
            .interact(f)
            .await
            .map_err(map_interact_err)?
    }

    /// Trägt höchstens `limit` vorgemerkte Änderungen ein. `false`: Der Index
    /// ist auf dem Stand des Verlaufs.
    pub async fn index(&self, limit: u32) -> Result<bool> {
        // Erst im Schritt lesen: Sonst käme nach [`Search::window`] noch Altes
        // dazu.
        let s = self.clone();
        self.run(move |c| index(c, limit, s.floor().unwrap_or(0)))
            .await
    }

    fn floor(&self) -> Option<u64> {
        self.state().floor
    }

    fn state(&self) -> MutexGuard<'_, Window> {
        self.window.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Beschränkt den Index auf Nachrichten ab `since` (Millisekunden): Ältere
    /// Einträge verschwinden, und nach einer Verlängerung merkt er fehlende
    /// vor. Die Nachrichten selbst bleiben. Gleichzeitig darf nur [`index`]
    /// laufen, kein zweiter Aufruf. Nach einem Fehler holt der nächste Aufruf
    /// alles Fehlende nach.
    ///
    /// [`index`]: Search::index
    pub async fn window(&self, since: u64) -> Result<()> {
        let since = since - since % DAY;
        let again = {
            let mut w = self.state();
            let same = w.floor == Some(since);
            if same && w.done {
                return Ok(());
            }
            // Ab jetzt nimmt der Index nichts Älteres mehr auf.
            *w = Window {
                floor: Some(since),
                done: false,
            };
            same
        };
        let done = self.run(|c| floor(c)).await?;
        if since > done {
            // Erst merken, dann entfernen: Nach einem Abbruch dazwischen darf
            // der Index nicht als vollständig gelten.
            self.run(move |c| set_floor(c, since)).await?;
        }
        let mut removed = 0;
        loop {
            let n = self
                .run(move |c| {
                    Ok(c.execute(
                        "DELETE FROM chat_search_messages WHERE id IN (
                             SELECT id FROM chat_search_messages WHERE time < ?1 LIMIT ?2)",
                        params![since, PRUNE],
                    )?)
                })
                .await?;
            removed += n;
            if n < PRUNE as usize {
                break;
            }
        }
        if since < done {
            let rooms: Vec<Vec<u8>> = self
                .run(|c| {
                    Ok(
                        c.prepare("SELECT DISTINCT room_id FROM chat_event_cache_events")?
                            .query_map([], |r| r.get(0))?
                            .collect::<rusqlite::Result<_>>()?,
                    )
                })
                .await?;
            for room in rooms {
                self.run(move |c| {
                    c.execute(
                        "INSERT OR IGNORE INTO chat_search_queue
                         SELECT event_id FROM chat_event_cache_events
                         WHERE room_id = ?1 AND (timestamp < ?3 AND timestamp >= ?2
                             OR timestamp IS NULL AND ?2 = 0)",
                        params![room, since, done],
                    )?;
                    Ok(())
                })
                .await?;
            }
            self.run(move |c| set_floor(c, since)).await?;
        }
        if removed > 0 || again {
            self.tidy().await?;
            self.shrink().await?;
        }
        self.state().done = true;
        Ok(())
    }

    /// Fasst den Index zusammen. Erst das gibt den Platz entfernter Einträge
    /// frei.
    async fn tidy(&self) -> Result<()> {
        let mut pages = -MERGE;
        loop {
            let work = self.run(move |c| merge(c, pages)).await?;
            // Unter zwei Änderungen war nichts mehr zu tun.
            if work < 2 {
                return Ok(());
            }
            pages = MERGE;
        }
    }

    /// Neueste Treffer zuerst. Alle Wörter müssen vorkommen, das letzte auch
    /// als Wortanfang.
    pub async fn find(&self, q: Query) -> Result<Vec<Hit>> {
        let Some(text) = fts(&q.text) else {
            return Ok(Vec::new());
        };
        self.run(move |c| find(c, &text, &q)).await
    }

    /// Nachrichten ohne Schlüssel in `rooms` ab `since`.
    pub async fn unreadable(&self, rooms: Vec<String>, since: Option<u64>) -> Result<u64> {
        self.run(move |c| {
            Ok(c.query_row(
                "SELECT count(*) FROM chat_search_messages
                 WHERE unreadable = 1 AND time >= ?1
                   AND CAST(room_id AS TEXT) IN (SELECT value FROM json_each(?2))",
                params![since.unwrap_or(0), serde_json::to_string(&rooms)?],
                |r| r.get(0),
            )?)
        })
        .await
    }

    /// Räume mit Nachrichten ohne Schlüssel.
    pub async fn unreadable_rooms(&self) -> Result<Vec<String>> {
        self.run(|c| {
            let mut q = c.prepare(
                "SELECT DISTINCT CAST(room_id AS TEXT) FROM chat_search_messages
                 WHERE unreadable = 1",
            )?;
            let rooms = q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(rooms)
        })
        .await
    }

    pub async fn coverage(&self, room: &RoomId) -> Result<Coverage> {
        let id = key(room);
        self.run(move |c| coverage(c, &id)).await
    }

    /// Belegter Platz in Bytes, ohne freie Seiten.
    pub async fn used(&self) -> Result<u64> {
        self.run(|c| used(c)).await
    }

    /// Belegt die Datenbank jetzt mehr als `limit`? Ein Messfehler ist ein
    /// Fehler, nie ein Nein.
    pub async fn exceeds(&self, limit: u64) -> Result<bool> {
        Ok(self.used().await? > limit)
    }

    /// Verkleinert die Datenbank auf `goal`, wenn sie mehr als `limit` belegt:
    /// erst Medien, dann die ältesten Nachrichten aus Räumen und Threads.
    /// Schlüssel und Raumdaten bleiben immer, ebenso Dateien, die noch
    /// hinausgehen sollen, und das Neueste je Raum. Entferntes lädt beim
    /// Hochscrollen nach. `false`: Was bleiben muss, belegt mehr als `goal`.
    ///
    /// Nur aufrufen, solange kein [`crate::EventCacheStore`] benutzt wird: Das
    /// SDK hält einen Teil des Verlaufs im Arbeitsspeicher.
    pub async fn trim(&self, limit: u64, goal: u64) -> Result<bool> {
        if self.used().await? <= limit {
            self.shrink().await?;
            return Ok(true);
        }
        let done = self.reduce(goal).await?;
        self.shrink().await?;
        Ok(done)
    }

    async fn reduce(&self, goal: u64) -> Result<bool> {
        while self.used().await? > goal {
            let n = self
                .run(|c| {
                    Ok(c.execute(
                        "DELETE FROM chat_media_media WHERE rowid IN (
                             SELECT rowid FROM chat_media_media
                             WHERE NOT ignore_policy ORDER BY last_access LIMIT ?1)",
                        [MEDIA],
                    )?)
                })
                .await?;
            if n == 0 {
                break;
            }
        }
        if self.used().await? <= goal {
            return Ok(true);
        }
        for cut in self.run(|c| cuts(c)).await? {
            self.run(move |c| remove(c, &cut)).await?;
            while self.index(PRUNE).await? {}
            if self.used().await? <= goal {
                return Ok(true);
            }
        }
        // Was zu keinem Verlauf mehr gehört, z. B. einzeln geladene
        // Nachrichten. Bearbeitungen und Reaktionen zu Sichtbarem bleiben.
        while self.used().await? > goal {
            let n = self
                .run(|c| {
                    Ok(c.execute(
                        "DELETE FROM chat_event_cache_events WHERE event_id IN (
                             SELECT event_id FROM chat_event_cache_events e
                             WHERE NOT EXISTS (
                                 SELECT 1 FROM chat_event_cache_event_chunks o
                                 WHERE o.event_id IN (e.event_id, e.relates_to))
                             ORDER BY timestamp LIMIT ?1)",
                        [PRUNE],
                    )?)
                })
                .await?;
            while self.index(PRUNE).await? {}
            if n == 0 {
                break;
            }
        }
        if self.used().await? > goal {
            self.tidy().await?;
        }
        Ok(self.used().await? <= goal)
    }

    /// Gibt freie Seiten an das Dateisystem zurück.
    async fn shrink(&self) -> Result<()> {
        loop {
            let (before, after) = self
                .run(|c| {
                    let before = pragma(c, "freelist_count")?;
                    let mut st = c.prepare(&format!("PRAGMA incremental_vacuum({VACUUM})"))?;
                    let mut rows = st.query([])?;
                    while rows.next()?.is_some() {}
                    Ok((before, pragma(c, "freelist_count")?))
                })
                .await?;
            if after == 0 || after >= before {
                return Ok(());
            }
        }
    }
}

fn key(room: &RoomId) -> Vec<u8> {
    LinkedChunkId::Room(room).storage_key().as_ref().to_vec()
}

fn pragma(c: &Connection, name: &str) -> Result<u64> {
    // SQLCipher beantwortet `page_size` selbst, als Text.
    let sql = format!("SELECT CAST({name} AS INTEGER) FROM pragma_{name}");
    Ok(c.query_row(&sql, [], |r| r.get(0))?)
}

fn used(c: &Connection) -> Result<u64> {
    let pages = pragma(c, "page_count")?.saturating_sub(pragma(c, "freelist_count")?);
    Ok(pages * pragma(c, "page_size")?)
}

/// Sichere FTS5-Abfrage: Jedes Wort steht in Anführungszeichen, die im Wort
/// selbst nicht vorkommen können.
fn fts(input: &str) -> Option<String> {
    let mut terms: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(MAX_TERMS)
        .map(|t| format!("\"{}\"", t.chars().take(MAX_TERM).collect::<String>()))
        .collect();
    terms.last_mut()?.push('*');
    Some(terms.join(" "))
}

fn find(c: &Connection, text: &str, q: &Query) -> Result<Vec<Hit>> {
    let mut st = c.prepare(
        "SELECT CAST(m.event_id AS TEXT), CAST(m.room_id AS TEXT), m.sender, m.time,
                snippet(chat_search_fts, 0, char(2), char(3), '…', 24)
         FROM chat_search_fts JOIN chat_search_messages m ON m.id = chat_search_fts.rowid
         WHERE chat_search_fts MATCH ?1 AND m.time >= ?2
           AND CAST(m.room_id AS TEXT) IN (SELECT value FROM json_each(?3))
           AND (?4 IS NULL OR m.sender = ?4)
           AND m.sender NOT IN (SELECT value FROM json_each(?5))
         ORDER BY m.time DESC, m.id DESC LIMIT ?6",
    )?;
    let rows = st.query_map(
        params![
            text,
            q.since.unwrap_or(0),
            serde_json::to_string(&q.rooms)?,
            q.sender,
            serde_json::to_string(&q.ignore)?,
            q.limit
        ],
        |r| {
            Ok(Hit {
                event: r.get(0)?,
                room: r.get(1)?,
                sender: r.get(2)?,
                time: r.get(3)?,
                snippet: r.get(4)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn floor(c: &Connection) -> Result<u64> {
    let v = c
        .prepare_cached("SELECT CAST(value AS INTEGER) FROM chat_event_cache_kv WHERE key = ?1")?
        .query_row([FLOOR], |r| r.get(0))
        .optional()?;
    Ok(v.unwrap_or(0))
}

fn set_floor(c: &Connection, since: u64) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO chat_event_cache_kv (key, value) VALUES (?1, CAST(?2 AS TEXT))",
        params![FLOOR, since],
    )?;
    Ok(())
}

/// Ein Schritt der Zusammenfassung; liefert die Zahl der Änderungen.
fn merge(c: &Connection, pages: i32) -> Result<u64> {
    let total = |c: &Connection| c.query_row("SELECT total_changes()", [], |r| r.get::<_, u64>(0));
    let before = total(c)?;
    c.execute(
        "INSERT INTO chat_search_fts (chat_search_fts, rank) VALUES ('merge', ?1)",
        [pages],
    )?;
    Ok(total(c)? - before)
}

fn index(c: &mut Connection, limit: u32, floor: u64) -> Result<bool> {
    let tx = c.transaction()?;
    let batch: Vec<Vec<u8>> = tx
        .prepare_cached("SELECT event_id FROM chat_search_queue LIMIT ?1")?
        .query_map([limit], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &batch {
        update(&tx, id, floor)?;
        tx.prepare_cached("DELETE FROM chat_search_queue WHERE event_id = ?1")?
            .execute([id])?;
    }
    tx.commit()?;
    Ok(batch.len() as u64 == u64::from(limit))
}

/// Ein gespeichertes Ereignis, soweit die Suche es braucht.
struct Stored {
    room: Vec<u8>,
    event: Value,
    unreadable: bool,
}

fn stored(room: Vec<u8>, content: &[u8]) -> Option<Stored> {
    let e: TimelineEvent = serde_json::from_slice(content).ok()?;
    Some(Stored {
        room,
        event: serde_json::from_str(e.raw().json().get()).ok()?,
        unreadable: e.kind.is_utd(),
    })
}

impl Stored {
    fn sender(&self) -> &str {
        self.event["sender"].as_str().unwrap_or_default()
    }

    /// Ersetzt diese Nachricht eine andere?
    fn replaces(&self) -> Option<&str> {
        let r = &self.event["content"]["m.relates_to"];
        (r["rel_type"] == "m.replace").then(|| r["event_id"].as_str())?
    }
}

/// Bringt den Eintrag zu `id` auf den Stand des Verlaufs.
fn update(c: &Connection, id: &[u8], floor: u64) -> Result<()> {
    // Wurde eine Bearbeitung entfernt, gilt wieder der frühere Text.
    let edited: Vec<Vec<u8>> = c
        .prepare_cached("SELECT event_id FROM chat_search_messages WHERE edit_id = ?1")?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for e in edited.iter().filter(|e| *e != id) {
        entry(c, e, floor)?;
    }
    if let Some(target) = entry(c, id, floor)? {
        entry(c, target.as_bytes(), floor)?;
    }
    Ok(())
}

/// Schreibt den Eintrag neu. Für eine Bearbeitung liefert sie statt dessen die
/// Kennung der bearbeiteten Nachricht. Vor `floor` entsteht kein Eintrag.
fn entry(c: &Connection, id: &[u8], floor: u64) -> Result<Option<String>> {
    c.prepare_cached("DELETE FROM chat_search_messages WHERE event_id = ?1")?
        .execute([id])?;
    let row = c
        .prepare_cached("SELECT room_id, content FROM chat_event_cache_events WHERE event_id = ?1")?
        .query_row([id], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
        })
        .optional()?;
    let Some(e) = row.and_then(|(room, content)| stored(room, &content)) else {
        return Ok(None);
    };
    if let Some(target) = e.replaces() {
        return Ok((!e.unreadable).then(|| target.to_owned()));
    }
    let time = e.event["origin_server_ts"].as_u64().unwrap_or(0);
    if time < floor {
        return Ok(None);
    }
    let (text, edit) = if e.unreadable {
        (String::new(), None)
    } else {
        if !matches!(
            e.event["type"].as_str(),
            Some("m.room.message" | "m.sticker")
        ) {
            return Ok(None);
        }
        // Eine gelöschte Nachricht hat keinen Text; Bearbeitungen zählen dann
        // auch nicht mehr.
        let Some(own) = body(&e.event["content"]) else {
            return Ok(None);
        };
        match edit(c, id, &e)? {
            Some((text, by)) => (text, Some(by)),
            None => (own, None),
        }
    };
    c.prepare_cached(
        "INSERT INTO chat_search_messages (event_id, room_id, sender, time, unreadable, edit_id, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        id,
        e.room,
        e.sender(),
        i64::try_from(time).unwrap_or(i64::MAX),
        e.unreadable,
        edit,
        text
    ])?;
    Ok(None)
}

/// Text und Kennung der neuesten gültigen Bearbeitung: gleicher Raum, gleicher
/// Absender.
fn edit(c: &Connection, id: &[u8], of: &Stored) -> Result<Option<(String, Vec<u8>)>> {
    let mut st = c.prepare_cached(
        "SELECT event_id, content FROM chat_event_cache_events
         WHERE room_id = ?1 AND relates_to = ?2 AND rel_type = 'm.replace'",
    )?;
    let rows = st.query_map(params![of.room, id], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    let mut newest = None;
    for row in rows {
        let (by, content) = row?;
        let Some(e) = stored(of.room.clone(), &content) else {
            continue;
        };
        if e.unreadable || e.sender() != of.sender() || e.event["type"] != of.event["type"] {
            continue;
        }
        let Some(text) = body(&e.event["content"]["m.new_content"]) else {
            continue;
        };
        let time = e.event["origin_server_ts"].as_u64().unwrap_or(0);
        if newest.as_ref().is_none_or(|(t, _)| time >= *t) {
            newest = Some((time, (text, by)));
        }
    }
    Ok(newest.map(|(_, e)| e))
}

/// Durchsuchbarer Text: ohne Zitat, bei Dateien mit Namen.
fn body(content: &Value) -> Option<String> {
    let mut text = content["body"].as_str()?;
    if content["m.relates_to"]["m.in_reply_to"].is_object() && text.starts_with("> ") {
        while text.starts_with('>') {
            text = text.split_once('\n').map_or("", |(_, rest)| rest);
        }
        text = text.trim_start_matches('\n');
    }
    // Die Marken der Fundstellen dürfen nicht aus der Nachricht stammen.
    let mut text = text.replace([MARK.0, MARK.1], "");
    if let Some(name) = content["filename"].as_str().filter(|n| *n != text) {
        text = format!("{text} {}", name.replace([MARK.0, MARK.1], ""));
    }
    Some(text)
}

/// Zeitpunkt, vor dem alles in einem Block liegt.
const NEWEST: &str = "SELECT max(e.timestamp) FROM chat_event_cache_event_chunks ec
     JOIN chat_event_cache_events e ON e.event_id = ec.event_id
     WHERE ec.linked_chunk_id = ?1 AND ec.chunk_id = ?2";

fn coverage(c: &Connection, id: &[u8]) -> Result<Coverage> {
    let mut chunks = c.prepare_cached(
        "SELECT previous, type FROM chat_event_cache_linked_chunks
         WHERE linked_chunk_id = ?1 AND id = ?2",
    )?;
    let mut newest = c.prepare_cached(NEWEST)?;
    let mut next: Option<u64> = c
        .query_row(
            "SELECT id FROM chat_event_cache_linked_chunks
             WHERE linked_chunk_id = ?1 AND next IS NULL",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    if next.is_none() {
        return Ok(Coverage::Nothing);
    }
    let mut since = None;
    while let Some(chunk) = next {
        let (previous, kind): (Option<u64>, String) =
            chunks.query_row(params![id, chunk], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if kind == "G" {
            return Ok(since.map_or(Coverage::Nothing, Coverage::Since));
        }
        // Der ganze Block zählt, nicht eine einzelne, vielleicht falsche Zeit.
        let t: Option<u64> = newest.query_row(params![id, chunk], |r| r.get(0))?;
        since = t.or(since);
        next = previous;
    }
    // Ein leerer Block ist nur der Anfangszustand.
    Ok(since.map_or(Coverage::Nothing, |_| Coverage::All))
}

/// Eine Stelle, vor der sich ein Verlauf entfernen lässt.
struct Cut {
    /// Raum, Thread, Angeheftetes oder Umgebung einer Fundstelle.
    chain: Vec<u8>,
    /// Alles davor entfernen; `None`: den ganzen Verlauf.
    chunk: Option<u64>,
    /// Die neueste entfernte Nachricht.
    time: u64,
}

/// Alle Stellen, älteste zuerst.
fn cuts(c: &Connection) -> Result<Vec<Cut>> {
    let chains: Vec<Vec<u8>> = c
        .prepare("SELECT DISTINCT linked_chunk_id FROM chat_event_cache_linked_chunks")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut all = c.prepare(
        "SELECT id, previous, next, type, EXISTS (
             SELECT 1 FROM chat_search_tokens t
             WHERE t.linked_chunk_id = l.linked_chunk_id AND t.chunk_id = l.id)
         FROM chat_event_cache_linked_chunks l WHERE linked_chunk_id = ?1",
    )?;
    let mut newest = c.prepare(NEWEST)?;
    let mut cuts = Vec::new();
    for id in chains {
        let mut chunks = HashMap::new();
        let mut at = None;
        for row in all.query_map([&id], |r| {
            Ok((
                r.get::<_, u64>(0)?,
                r.get::<_, Option<u64>>(1)?,
                r.get::<_, Option<u64>>(2)?,
                r.get::<_, String>(3)? == "G",
                r.get::<_, bool>(4)?,
            ))
        })? {
            let (chunk, previous, next, gap, token) = row?;
            if previous.is_none() {
                at = Some(chunk);
            }
            chunks.insert(chunk, (next, gap, token));
        }
        let mut time = None;
        // Jeder Block kommt höchstens einmal vor, auch bei beschädigter Kette.
        while let Some((chunk, (next, gap, token))) = at.and_then(|c| chunks.remove_entry(&c)) {
            if let Some(time) = time.filter(|_| gap || token) {
                cuts.push(Cut {
                    chain: id.clone(),
                    chunk: Some(chunk),
                    time,
                });
            }
            let t: Option<u64> = newest.query_row(params![id, chunk], |r| r.get(0))?;
            time = time.max(t);
            at = next;
        }
        // Was ein Raum zuletzt zeigt, bleibt. Threads und Ausschnitte lädt das
        // SDK beim nächsten Öffnen vollständig neu.
        if !id.starts_with(b"!") {
            cuts.push(Cut {
                chain: id,
                chunk: None,
                time: time.unwrap_or(0),
            });
        }
    }
    cuts.sort_by_key(|c| c.time);
    Ok(cuts)
}

/// Entfernt den Verlauf vor `cut` und setzt eine Lücke an seine Stelle. Ein
/// ganzer Verlauf verschwindet ohne Lücke.
fn remove(c: &mut Connection, cut: &Cut) -> Result<()> {
    let tx = c.transaction()?;
    let id = &cut.chain;
    let Some(before) = cut.chunk else {
        tx.execute(
            "DELETE FROM chat_event_cache_events WHERE event_id IN (
                 SELECT event_id FROM chat_event_cache_event_chunks WHERE linked_chunk_id = ?1)
             AND NOT EXISTS (
                 SELECT 1 FROM chat_event_cache_event_chunks o
                 WHERE o.event_id = chat_event_cache_events.event_id AND o.linked_chunk_id != ?1)",
            [id],
        )?;
        tx.execute(
            "DELETE FROM chat_event_cache_linked_chunks WHERE linked_chunk_id = ?1",
            [id],
        )?;
        return Ok(tx.commit()?);
    };
    let (first, gap): (Option<u64>, bool) = tx.query_row(
        "SELECT previous, type = 'G' FROM chat_event_cache_linked_chunks
         WHERE linked_chunk_id = ?1 AND id = ?2",
        params![id, before],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let new: u64 = tx.query_row(
        "SELECT max(id) + 1 FROM chat_event_cache_linked_chunks WHERE linked_chunk_id = ?1",
        [id],
        |r| r.get(0),
    )?;
    let mut old = first;
    while let Some(chunk) = old {
        old = tx.query_row(
            "SELECT previous FROM chat_event_cache_linked_chunks
             WHERE linked_chunk_id = ?1 AND id = ?2",
            params![id, chunk],
            |r| r.get(0),
        )?;
        // Was ein anderer Verlauf noch zeigt (z. B. angeheftet), bleibt.
        tx.execute(
            "DELETE FROM chat_event_cache_events WHERE event_id IN (
                 SELECT event_id FROM chat_event_cache_event_chunks
                 WHERE linked_chunk_id = ?1 AND chunk_id = ?2)
             AND NOT EXISTS (
                 SELECT 1 FROM chat_event_cache_event_chunks o
                 WHERE o.event_id = chat_event_cache_events.event_id AND o.linked_chunk_id != ?1)",
            params![id, chunk],
        )?;
        tx.execute(
            "DELETE FROM chat_event_cache_linked_chunks WHERE linked_chunk_id = ?1 AND id = ?2",
            params![id, chunk],
        )?;
    }
    if gap {
        tx.execute(
            "UPDATE chat_event_cache_linked_chunks SET previous = NULL
             WHERE linked_chunk_id = ?1 AND id = ?2",
            params![id, before],
        )?;
    } else {
        tx.execute(
            "INSERT INTO chat_event_cache_linked_chunks (linked_chunk_id, id, previous, next, type)
             VALUES (?1, ?2, NULL, ?3, 'G')",
            params![id, new, before],
        )?;
        tx.execute(
            "INSERT INTO chat_event_cache_gap_chunks (linked_chunk_id, chunk_id, prev_token)
             SELECT ?1, ?2, prev_token FROM chat_search_tokens
             WHERE linked_chunk_id = ?1 AND chunk_id = ?3",
            params![id, new, before],
        )?;
        tx.execute(
            "UPDATE chat_event_cache_linked_chunks SET previous = ?2
             WHERE linked_chunk_id = ?1 AND id = ?3",
            params![id, new, before],
        )?;
    }
    tx.commit()?;
    Ok(())
}
