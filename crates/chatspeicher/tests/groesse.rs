//! Messung mit einem sehr großen Raum (nicht im normalen Lauf):
//! `cargo test --release -p chatspeicher --test groesse -- --ignored --nocapture`

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use chatspeicher::search::Query;
use chatspeicher::{EventCacheStore, Search};
use matrix_sdk_base::event_cache::store::{
    DEFAULT_CHUNK_CAPACITY, EventCacheStore as _, integration_tests::make_test_event,
};
use matrix_sdk_common::linked_chunk::{
    ChunkContent, ChunkIdentifier, LinkedChunkId, Position, Update,
};
use ruma::room_id;
use tresor::{KdfParams, Vault};

const NACHRICHTEN: usize = 100_000;

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn messung_grosser_raum() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).unwrap();
    let pw: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let v = Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM);
    let v = Arc::new(v.unwrap());
    let s = EventCacheStore::open(v.clone(), v.open_chat().unwrap());
    let search = Search::open(v.clone(), v.open_chat().unwrap());
    let room = room_id!("!gross:example.org");
    let id = LinkedChunkId::Room(room);
    let chunks = NACHRICHTEN.div_ceil(DEFAULT_CHUNK_CAPACITY) as u64;

    // Daneben schreibt und liest „Mail“ in der Hauptdatenbank.
    let stop = Arc::new(AtomicBool::new(false));
    let mail = std::thread::spawn({
        let (v, stop) = (v.clone(), stop.clone());
        move || {
            let (mut max, mut n) = (0.0f64, 0u32);
            while !stop.load(Ordering::Relaxed) {
                let t = Instant::now();
                v.set_auto_lock_minutes(15 + n % 30).unwrap();
                v.auto_lock_minutes().unwrap();
                max = max.max(t.elapsed().as_secs_f64());
                n += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            (max * 1e3, n)
        }
    });

    let mut slowest = 0.0f64;
    let start = Instant::now();
    for c in 0..chunks {
        let items = (0..DEFAULT_CHUNK_CAPACITY)
            .map(|i| make_test_event(room, &format!("Nachricht {c}-{i} {}", "x".repeat(120))))
            .collect();
        let t = Instant::now();
        s.handle_linked_chunk_updates(
            id,
            vec![
                Update::NewItemsChunk {
                    previous: c.checked_sub(1).map(ChunkIdentifier::new),
                    new: ChunkIdentifier::new(c),
                    next: None,
                },
                Update::PushItems {
                    at: Position::new(ChunkIdentifier::new(c), 0),
                    items,
                },
            ],
        )
        .await
        .unwrap();
        slowest = slowest.max(t.elapsed().as_secs_f64());
    }
    println!(
        "schreiben: {:.1} s, langsamster Block {:.1} ms",
        start.elapsed().as_secs_f64(),
        slowest * 1e3
    );

    let t = Instant::now();
    let last = s.load_last_chunk(id).await.unwrap().0.unwrap();
    println!("neueste Seite: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    assert!(matches!(&last.content, ChunkContent::Items(i) if i.len() == DEFAULT_CHUNK_CAPACITY));

    let t = Instant::now();
    let meta = s.load_all_chunks_metadata(id).await.unwrap();
    println!(
        "Übersicht ({} Seiten): {:.1} ms",
        meta.len(),
        t.elapsed().as_secs_f64() * 1e3
    );

    let (mut before, mut sum, mut max, mut n) = (last.identifier, 0.0, 0.0f64, 0);
    loop {
        let t = Instant::now();
        let Some(c) = s.load_previous_chunk(id, before).await.unwrap() else {
            break;
        };
        let ms = t.elapsed().as_secs_f64() * 1e3;
        (before, sum, max, n) = (c.identifier, sum + ms, max.max(ms), n + 1);
    }
    println!(
        "ältere Seite: Mittel {:.1} ms, höchstens {max:.1} ms, {n} Seiten",
        sum / n as f64
    );

    let (start, mut slowest) = (Instant::now(), 0.0f64);
    loop {
        let t = Instant::now();
        let more = search.index(200).await.unwrap();
        slowest = slowest.max(t.elapsed().as_secs_f64());
        if !more {
            break;
        }
    }
    println!(
        "Suchindex: {:.1} s, langsamster Schritt {:.1} ms",
        start.elapsed().as_secs_f64(),
        slowest * 1e3
    );
    for (text, what) in [("nachricht", "alle"), ("700-12", "wenige")] {
        let t = Instant::now();
        let q = Query {
            text: text.into(),
            rooms: vec![room.to_string()],
            limit: 100,
            ..Query::default()
        };
        let n = search.find(q).await.unwrap().len();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        println!("Suche, {what} passen: {ms:.1} ms, {n} Treffer");
    }
    let t = Instant::now();
    search.coverage(room).await.unwrap();
    println!("Abdeckung: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    stop.store(true, Ordering::Relaxed);
    let (max, n) = mail.join().unwrap();
    println!("Mail daneben: {n} Zugriffe, längster {max:.1} ms");
    let size: u64 = std::fs::read_dir(v.dir())
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .sum();
    println!("Größe: {:.0} MB", size as f64 / 1e6);
}
