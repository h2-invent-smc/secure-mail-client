//! Suchindex und Speichergrenze gegen den Verlauf, wie ihn das SDK schreibt.

use std::sync::Arc;

use chatspeicher::search::{Coverage, Hit, Query};
use chatspeicher::{EventCacheStore, MediaStore, Search};
use matrix_sdk_base::deserialized_responses::TimelineEvent;
use matrix_sdk_base::event_cache::Gap;
use matrix_sdk_base::event_cache::store::{DEFAULT_CHUNK_CAPACITY, EventCacheStore as _};
use matrix_sdk_base::media::store::{IgnoreMediaRetentionPolicy, MediaStore as _};
use matrix_sdk_base::media::{MediaFormat, MediaRequestParameters};
use matrix_sdk_common::linked_chunk::{ChunkContent, LinkedChunk, LinkedChunkId};
use ruma::events::room::MediaSource;
use ruma::serde::Raw;
use ruma::{RoomId, event_id, mxc_uri, room_id};
use serde_json::{Value, json};
use tresor::{KdfParams, Vault};

type Chunk = LinkedChunk<DEFAULT_CHUNK_CAPACITY, TimelineEvent, Gap>;

struct Test {
    _dir: tempfile::TempDir,
    vault: Arc<Vault>,
    session: u64,
    store: EventCacheStore,
    search: Search,
}

fn setup() -> Test {
    let dir = tempfile::tempdir().unwrap();
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).unwrap();
    let pw: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let v = Arc::new(Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM).unwrap());
    let s = v.open_chat().unwrap();
    Test {
        _dir: dir,
        vault: v.clone(),
        session: s,
        store: EventCacheStore::open(v.clone(), s),
        search: Search::open(v, s),
    }
}

fn raw(id: &str, sender: &str, time: u64, kind: &str, content: Value) -> TimelineEvent {
    let e = json!({
        "event_id": id, "sender": sender, "origin_server_ts": time,
        "type": kind, "content": content,
    });
    TimelineEvent::from_plaintext(Raw::new(&e).unwrap().cast_unchecked())
}

fn text(id: &str, time: u64, body: &str) -> TimelineEvent {
    let c = json!({"msgtype": "m.text", "body": body});
    raw(id, "@ben:example.org", time, "m.room.message", c)
}

fn edit(id: &str, sender: &str, time: u64, of: &str, body: &str) -> TimelineEvent {
    let c = json!({
        "msgtype": "m.text", "body": format!("* {body}"),
        "m.new_content": {"msgtype": "m.text", "body": body},
        "m.relates_to": {"rel_type": "m.replace", "event_id": of},
    });
    raw(id, sender, time, "m.room.message", c)
}

fn gap(token: &str) -> Gap {
    Gap {
        token: token.into(),
    }
}

impl Test {
    async fn write(&self, room: &RoomId, chunk: &mut Chunk) {
        self.write_to(LinkedChunkId::Room(room), chunk).await;
    }

    async fn write_to(&self, id: LinkedChunkId<'_>, chunk: &mut Chunk) {
        let updates = chunk.updates().unwrap().take();
        self.store
            .handle_linked_chunk_updates(id, updates)
            .await
            .unwrap();
        while self.search.index(7).await.unwrap() {}
    }

    async fn save(&self, room: &RoomId, e: TimelineEvent) {
        self.store.save_event(room, e).await.unwrap();
        while self.search.index(7).await.unwrap() {}
    }

    async fn hits(&self, q: Query) -> Vec<Hit> {
        self.search.find(q).await.unwrap()
    }

    async fn ids(&self, room: &RoomId, text: &str) -> Vec<String> {
        let q = query(room, text);
        self.hits(q).await.into_iter().map(|h| h.event).collect()
    }
}

fn query(room: &RoomId, text: &str) -> Query {
    Query {
        text: text.into(),
        rooms: vec![room.to_string()],
        limit: 50,
        ..Query::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn findet_bearbeitet_geloescht_und_filtert() {
    let t = setup();
    let (a, b) = (room_id!("!a:example.org"), room_id!("!b:example.org"));
    t.save(a, text("$1", 1_000, "Der Entwurf liegt im Ordner"))
        .await;
    t.save(a, text("$2", 2_000, "Schöne Entwürfe\u{2}!")).await;
    t.save(b, text("$3", 3_000, "Entwurf im anderen Raum"))
        .await;
    let c = json!({"msgtype": "m.file", "body": "Bitte prüfen", "filename": "Angebot.pdf"});
    t.save(
        a,
        raw("$4", "@carla:example.org", 4_000, "m.room.message", c),
    )
    .await;

    // Wortanfang, ohne Akzente, neueste zuerst, nur der gewählte Raum.
    assert_eq!(t.ids(a, "entwu").await, ["$2", "$1"]);
    assert_eq!(t.ids(a, "ordner ENTWURF").await, ["$1"]);
    assert_eq!(t.ids(a, "angebot pdf").await, ["$4"]);
    // Zeichen der Abfragesprache wirken nicht.
    for s in [
        "\"",
        "ordner OR angebot",
        "text:entwurf",
        "NEAR(a b)",
        "  ",
        "entwurf NOT x",
    ] {
        assert_eq!(t.ids(a, s).await, [""; 0], "{s}");
    }
    let hit = &t.hits(query(a, "entwürfe")).await[0];
    assert_eq!(hit.snippet, "Schöne \u{2}Entwürfe\u{3}!");
    assert_eq!((hit.time, hit.sender.as_str()), (2_000, "@ben:example.org"));

    let mut q = query(a, "entwu");
    q.since = Some(1_500);
    assert_eq!(t.hits(q).await.len(), 1);
    let mut q = query(a, "angebot");
    q.sender = Some("@ben:example.org".into());
    assert_eq!(t.hits(q.clone()).await.len(), 0);
    q.sender = Some("@carla:example.org".into());
    assert_eq!(t.hits(q.clone()).await.len(), 1);
    q.ignore = vec!["@carla:example.org".into()];
    assert_eq!(t.hits(q).await.len(), 0);

    // Eine Bearbeitung ersetzt den Text, eine fremde nicht.
    t.save(
        a,
        edit("$5", "@ben:example.org", 5_000, "$1", "Alles fertig"),
    )
    .await;
    t.save(a, edit("$6", "@carla:example.org", 6_000, "$1", "Gekapert"))
        .await;
    assert_eq!(t.ids(a, "ordner").await, [""; 0]);
    assert_eq!(t.ids(a, "gekapert").await, [""; 0]);
    assert_eq!(t.ids(a, "fertig").await, ["$1"]);
    // Gelöschte Bearbeitung: wieder der frühere Text.
    t.save(
        a,
        raw("$5", "@ben:example.org", 5_000, "m.room.message", json!({})),
    )
    .await;
    assert_eq!(t.ids(a, "fertig").await, [""; 0]);
    assert_eq!(t.ids(a, "ordner").await, ["$1"]);
    // Gelöschte Nachricht.
    t.save(
        a,
        raw("$1", "@ben:example.org", 1_000, "m.room.message", json!({})),
    )
    .await;
    assert_eq!(t.ids(a, "ordner").await, [""; 0]);
    // Bearbeitung kommt vor der Nachricht an.
    t.save(a, edit("$8", "@ben:example.org", 8_000, "$7", "Neuer Text"))
        .await;
    t.save(a, text("$7", 7_000, "Alter Text")).await;
    assert_eq!(t.ids(a, "text").await, ["$7"]);
    assert_eq!(t.ids(a, "alter").await, [""; 0]);

    t.store.clear_all_events(Some(a)).await.unwrap();
    while t.search.index(7).await.unwrap() {}
    assert_eq!(t.ids(a, "text").await, [""; 0]);
    assert_eq!(t.ids(b, "entwurf").await, ["$3"]);
}

/// Sechs Seiten Verlauf, von neu nach alt geladen wie im SDK.
async fn paged(t: &Test, room: &RoomId, chunk: &mut Chunk, pages: u64) {
    chunk.push_gap_back(gap("t0"));
    let page = |p: u64| {
        (0..100u32).map(move |i| {
            let n = 1_000_000 - (p + 1) * 1_000 + u64::from(i);
            text(
                &format!("$p{p}-{i}"),
                n,
                &format!("Seite{p} {}", "x".repeat(500)),
            )
        })
    };
    chunk.push_items_back(page(0));
    t.write(room, chunk).await;
    for p in 1..pages {
        let g = chunk.chunks().find(|c| c.is_gap()).unwrap().identifier();
        let at = chunk
            .replace_gap_at(page(p).collect::<Vec<_>>(), g)
            .unwrap()
            .first_position();
        if p + 1 < pages {
            chunk.insert_gap_at(gap(&format!("t{p}")), at).unwrap();
        }
        t.write(room, chunk).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn abdeckung_nennt_den_lueckenlosen_teil() {
    let t = setup();
    let room = room_id!("!a:example.org");
    assert_eq!(t.search.coverage(room).await.unwrap(), Coverage::Nothing);
    let mut chunk = Chunk::new_with_update_history();
    paged(&t, room, &mut chunk, 3).await;
    assert_eq!(t.search.coverage(room).await.unwrap(), Coverage::All);
    // Eine neue Lücke nach einer Pause: Nur das Neueste ist vollständig.
    chunk.push_gap_back(gap("spaeter"));
    chunk.push_items_back([text("$neu", 2_000_000, "neu")]);
    t.write(room, &mut chunk).await;
    assert_eq!(
        t.search.coverage(room).await.unwrap(),
        Coverage::Since(2_000_000)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn speichergrenze_entfernt_aeltestes_und_laesst_sich_nachladen() {
    let t = setup();
    let (a, b) = (room_id!("!a:example.org"), room_id!("!b:example.org"));
    let mut chunk = Chunk::new_with_update_history();
    paged(&t, a, &mut chunk, 20).await;
    t.save(b, text("$b", 1, "Seite19 im Raum ohne Lücke")).await;
    let used = t.search.used().await.unwrap();
    // Unter der Grenze bleibt alles.
    t.search.trim(used, 0).await.unwrap();
    assert_eq!(t.search.coverage(a).await.unwrap(), Coverage::All);

    t.search.trim(used - 1, used / 2).await.unwrap();
    let now = t.search.used().await.unwrap();
    assert!(now <= used / 2 && now > used / 3, "{used} -> {now}");
    assert_eq!(t.ids(a, "Seite19").await, [""; 0]);
    assert_eq!(t.ids(a, "Seite0").await.len(), 50);
    assert_eq!(t.ids(b, "Seite19").await, ["$b"]);

    // Das SDK liest den Rest und findet vorn die Lücke mit der Marke, die zum
    // ältesten verbliebenen Block gehört.
    let id = LinkedChunkId::Room(a);
    let (last, generator) = t.store.load_last_chunk(id).await.unwrap();
    let mut at = last.unwrap();
    let mut oldest = None;
    while !matches!(at.content, ChunkContent::Gap(_)) {
        if let ChunkContent::Items(i) = &at.content {
            oldest = i
                .first()
                .map(|e| e.event_id().unwrap().to_string())
                .or(oldest);
        }
        at = t
            .store
            .load_previous_chunk(id, at.identifier)
            .await
            .unwrap()
            .expect("Lücke");
    }
    let ChunkContent::Gap(g) = &at.content else {
        unreachable!()
    };
    let page = oldest.unwrap();
    let page = page[2..].split('-').next().unwrap();
    assert_eq!(g.token, format!("t{page}"));
    assert!(at.previous.is_none());
    assert!(generator.current() >= at.identifier);

    // Ganz klein: Die neueste Seite bleibt immer.
    assert!(!t.search.trim(0, 0).await.unwrap());
    assert_eq!(t.ids(a, "Seite0").await.len(), 50);
    assert_eq!(t.ids(a, "Seite1").await, [""; 0]);
}

/// Dateien in der Warteschlange stehen nur hier; ohne sie ginge die Nachricht
/// verloren.
#[tokio::test(flavor = "multi_thread")]
async fn speichergrenze_behaelt_was_noch_hinausgeht() {
    let t = setup();
    let media = MediaStore::open(t.vault.clone(), t.session).await.unwrap();
    let request = |uri: &ruma::MxcUri| MediaRequestParameters {
        source: MediaSource::Plain(uri.to_owned()),
        format: MediaFormat::File,
    };
    let (seen, pending) = (
        request(mxc_uri!("mxc://example.org/gesehen")),
        request(mxc_uri!("mxc://example.org/offen")),
    );
    for (r, keep) in [
        (&seen, IgnoreMediaRetentionPolicy::No),
        (&pending, IgnoreMediaRetentionPolicy::Yes),
    ] {
        let data = vec![7; 200_000];
        media.add_media_content(r, data, keep).await.unwrap();
    }
    t.search.trim(0, 0).await.unwrap();
    assert!(media.get_media_content(&seen).await.unwrap().is_none());
    assert!(media.get_media_content(&pending).await.unwrap().is_some());
}

/// Der ganze Verlauf unter `id`, vom Ende her gelesen wie im SDK, und die Marke
/// der Lücke davor.
async fn chain(t: &Test, id: LinkedChunkId<'_>) -> (Vec<String>, Option<String>) {
    let (mut at, _) = t.store.load_last_chunk(id).await.unwrap();
    let mut events = Vec::new();
    while let Some(c) = at {
        match &c.content {
            ChunkContent::Gap(g) => return (events, Some(g.token.clone())),
            ChunkContent::Items(i) => {
                let ids = i.iter().map(|e| e.event_id().unwrap().to_string());
                events.splice(0..0, ids);
            }
        }
        at = t.store.load_previous_chunk(id, c.identifier).await.unwrap();
    }
    (events, None)
}

#[tokio::test(flavor = "multi_thread")]
async fn speichergrenze_erfasst_threads() {
    let t = setup();
    let room = room_id!("!a:example.org");
    let mut chunk = Chunk::new_with_update_history();
    paged(&t, room, &mut chunk, 4).await;
    let empty = t.search.used().await.unwrap();

    // Thread mit einer alten Nachricht, die auch im Raum steht, und vielen nur
    // hier geladenen.
    let root = event_id!("$p3-0");
    let id = LinkedChunkId::Thread(room, root);
    let old = |n: u64| {
        text(
            &format!("$t{n}"),
            500_000 + n,
            &format!("Antwort {}", "y".repeat(900)),
        )
    };
    let shared = text("$p3-0", 996_000, &format!("Seite3 {}", "x".repeat(500)));
    let mut thread = Chunk::new_with_update_history();
    thread.push_items_back([shared]);
    thread.push_items_back((0..3_000u32).map(|n| old(n.into())));
    t.write_to(id, &mut thread).await;
    // Und einzeln geladene Nachrichten ohne Verlauf.
    let loose = (0..300).map(|n| text(&format!("$l{n}"), 400_000 + n, &"z".repeat(900)));
    for e in loose {
        t.store.save_event(room, e).await.unwrap();
    }
    while t.search.index(1_000).await.unwrap() {}
    let used = t.search.used().await.unwrap();
    assert!(used > 3 * empty, "{empty} -> {used}");

    // Das Ziel lässt sich nur erreichen, wenn der Thread geht.
    assert!(t.search.trim(used - 1, empty).await.unwrap());
    assert!(t.search.used().await.unwrap() <= empty);
    assert_eq!(chain(&t, id).await, (vec![], None));
    assert_eq!(t.ids(room, "Antwort").await, [""; 0]);
    let (events, gap) = chain(&t, LinkedChunkId::Room(room)).await;
    assert_eq!(events.last().unwrap(), "$p0-99");
    // Was der Raum zeigt, ist lesbar; davor steht eine Lücke zum Nachladen.
    assert!(events.contains(&"$p3-0".to_owned()) || gap.is_some());

    // Der Thread lädt danach neu, auch mit der gemeinsamen Nachricht.
    let mut thread = Chunk::new_with_update_history();
    thread.push_items_back([text("$p3-0", 996_000, "Seite3"), old(0)]);
    t.write_to(id, &mut thread).await;
    assert_eq!(chain(&t, id).await.0, ["$p3-0", "$t0"]);
    assert_eq!(t.ids(room, "Antwort").await, ["$t0"]);

    // Ohne Platz bleibt nur das Neueste des Raums, und das meldet die Suche.
    assert!(!t.search.trim(0, 0).await.unwrap());
    let (events, gap) = chain(&t, LinkedChunkId::Room(room)).await;
    assert_eq!((events.len(), gap.as_deref()), (100, Some("t0")));
    assert_eq!(chain(&t, id).await, (vec![], None));
    let left = t.store.get_room_events(room, None, None).await.unwrap();
    assert_eq!(left.len(), 100);
}

#[tokio::test(flavor = "multi_thread")]
async fn kuerzerer_zeitraum_leert_den_index() {
    const DAY: u64 = 86_400_000;
    let t = setup();
    let room = room_id!("!a:example.org");
    for n in 1..=2_500u64 {
        let e = text(
            &format!("$n{n}"),
            n * DAY / 10,
            &format!("Tag {}", "w".repeat(300)),
        );
        t.store.save_event(room, e).await.unwrap();
    }
    // Eine späte Bearbeitung holt eine alte Nachricht nicht zurück.
    let e = edit("$e", "@ben:example.org", 249 * DAY, "$n5", "Tag geändert");
    t.store.save_event(room, e).await.unwrap();
    while t.search.index(1_000).await.unwrap() {}
    let count = async |since: u64| {
        let mut q = query(room, "tag");
        q.limit = 10_000;
        q.since = Some(since);
        t.hits(q).await.len()
    };
    let events = async || {
        t.store
            .get_room_events(room, None, None)
            .await
            .unwrap()
            .len()
    };
    assert_eq!((count(0).await, events().await), (2_500, 2_501));
    let full = t.search.used().await.unwrap();

    // Kürzer: Der Index gibt Einträge und Platz frei, die Nachrichten bleiben.
    t.search.window(200 * DAY + 5).await.unwrap();
    assert_eq!((count(0).await, events().await), (501, 2_501));
    let less = t.search.used().await.unwrap();
    assert!(full - less > 400_000, "{full} -> {less}");
    while t.search.index(1_000).await.unwrap() {}
    assert_eq!(count(0).await, 501);

    // Neu geöffnet, etwas länger: Genau das Fehlende kommt dazu.
    let s = Search::open(t.vault.clone(), t.session);
    s.window(100 * DAY).await.unwrap();
    while s.index(1_000).await.unwrap() {}
    assert_eq!(count(0).await, 1_501);
    s.window(0).await.unwrap();
    while s.index(1_000).await.unwrap() {}
    assert_eq!(count(0).await, 2_500);
    assert_eq!(t.ids(room, "geändert").await, ["$n5"]);
}

/// Bricht jeden der Schritte einmal ab. Der nächste Aufruf mit demselben
/// Zeitraum muss alles nachholen.
#[tokio::test(flavor = "multi_thread")]
async fn zeitraum_holt_nach_einem_fehler_alles_nach() {
    const DAY: u64 = 86_400_000;
    let fail = [
        "BEFORE DELETE ON chat_search_messages WHEN OLD.time < 15 * 86400000",
        "BEFORE INSERT ON chat_event_cache_kv WHEN NEW.key = 'smc_search_floor'",
        "BEFORE INSERT ON chat_search_queue",
    ];
    // Kürzer, dann wieder länger; gestört wird jeweils ein Schritt.
    for (since, left, steps) in [(20u64, 11, &fail[..2]), (0, 30, &fail[1..])] {
        for step in steps {
            let t = setup();
            let room = room_id!("!a:example.org");
            for n in 1..=30u64 {
                let e = text(&format!("$n{n}"), n * DAY, &format!("Tag {n}"));
                t.store.save_event(room, e).await.unwrap();
            }
            while t.search.index(1_000).await.unwrap() {}
            if since == 0 {
                t.search.window(20 * DAY).await.unwrap();
            }
            let sql = |s: String| {
                let r = t
                    .vault
                    .with_chat_conn(t.session, |c| Ok(c.execute_batch(&s)?));
                r.unwrap();
            };
            sql(format!(
                "CREATE TRIGGER stoerung {step} BEGIN SELECT RAISE(ABORT, 'Test'); END"
            ));
            for _ in 0..2 {
                assert!(t.search.window(since * DAY).await.is_err(), "{step}");
            }
            sql("DROP TRIGGER stoerung".into());
            t.search.window(since * DAY).await.unwrap();
            while t.search.index(1_000).await.unwrap() {}
            assert_eq!(t.ids(room, "tag").await.len(), left, "{step}");
            // Auch gespeichert: Neu geöffnet gilt dasselbe.
            let s = Search::open(t.vault.clone(), t.session);
            s.window(0).await.unwrap();
            while s.index(1_000).await.unwrap() {}
            assert_eq!(t.ids(room, "tag").await.len(), 30, "{step}");
        }
    }
}

/// Zwischen Ziel und Grenze ist das Aufräumen unvollständig, und wer nicht
/// messen kann, meldet nie „passt“.
#[tokio::test(flavor = "multi_thread")]
async fn unvollstaendiges_aufraeumen_und_messfehler() {
    let t = setup();
    let room = room_id!("!a:example.org");
    let mut chunk = Chunk::new_with_update_history();
    paged(&t, room, &mut chunk, 20).await;
    let full = t.search.used().await.unwrap();
    assert!(t.search.exceeds(full - 1).await.unwrap());
    assert!(!t.search.exceeds(full).await.unwrap());
    // Die neueste Seite muss bleiben und belegt mehr als das Ziel.
    assert!(!t.search.trim(full - 1, 1).await.unwrap());
    assert!(!t.search.exceeds(full - 1).await.unwrap());
    t.vault.lock();
    assert!(t.search.exceeds(u64::MAX).await.is_err());
}

/// Gespeicherte Dateien über der Grenze kommen nicht in den Arbeitsspeicher.
#[tokio::test(flavor = "multi_thread")]
async fn gespeicherte_datei_nur_bis_zur_grenze() {
    let t = setup();
    let store = MediaStore::open(t.vault.clone(), t.session).await.unwrap();
    let request = MediaRequestParameters {
        source: MediaSource::Plain(mxc_uri!("mxc://example.org/a").to_owned()),
        format: MediaFormat::File,
    };
    assert_eq!(store.bounded(&request, 10).await.unwrap(), None);
    let keep = IgnoreMediaRetentionPolicy::No;
    let data = vec![1; 1_000];
    store
        .add_media_content(&request, data.clone(), keep)
        .await
        .unwrap();
    assert_eq!(store.bounded(&request, 999).await.unwrap(), Some(None));
    assert_eq!(
        store.bounded(&request, 1_000).await.unwrap(),
        Some(Some(data))
    );
}
