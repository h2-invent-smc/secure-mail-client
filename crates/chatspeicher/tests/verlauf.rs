//! Ein Verlauf bleibt speicherbar, auch wenn das SDK seinen ersten Abschnitt
//! nicht meldet (`restore_first_chunk`). Sonst fehlen neue Antworten in einem
//! geöffneten Thread bis zum Neustart.

use std::sync::Arc;

use chatspeicher::EventCacheStore;
use matrix_sdk_base::event_cache::{
    Event, Gap,
    store::{EventCacheStore as _, integration_tests::make_test_event},
};
use matrix_sdk_common::linked_chunk::{
    ChunkContent, ChunkIdentifier, LinkedChunkId, Position, Update,
};
use ruma::{event_id, room_id};
use tresor::{KdfParams, Vault};

fn thread() -> LinkedChunkId<'static> {
    LinkedChunkId::Thread(
        room_id!("!raum:example.org"),
        event_id!("$anfang:example.org"),
    )
}

fn store() -> (tempfile::TempDir, EventCacheStore) {
    let dir = tempfile::tempdir().unwrap();
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).unwrap();
    let pw: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let v = Arc::new(Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM).unwrap());
    let session = v.open_chat().unwrap();
    (dir, EventCacheStore::open(v, session))
}

fn gap(previous: u64, new: u64) -> Update<Event, Gap> {
    Update::NewGapChunk {
        previous: Some(ChunkIdentifier::new(previous)),
        new: ChunkIdentifier::new(new),
        next: None,
        gap: Gap {
            token: "weiter".to_owned(),
        },
    }
}

fn items(previous: Option<u64>, new: u64) -> Update<Event, Gap> {
    Update::NewItemsChunk {
        previous: previous.map(ChunkIdentifier::new),
        new: ChunkIdentifier::new(new),
        next: None,
    }
}

fn push(chunk: u64, text: &str) -> Update<Event, Gap> {
    Update::PushItems {
        at: Position::new(ChunkIdentifier::new(chunk), 0),
        items: vec![make_test_event(thread().room_id(), text)],
    }
}

/// Nachrichten je Abschnitt; eine Lücke ist `None`.
async fn chunks(s: &EventCacheStore) -> Vec<Option<usize>> {
    let all = s.load_all_chunks(thread()).await.unwrap();
    let count = all.iter().map(|c| match &c.content {
        ChunkContent::Items(i) => Some(i.len()),
        ChunkContent::Gap(_) => None,
    });
    count.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn neue_antwort_ohne_gemeldeten_ersten_abschnitt() {
    let (_dir, s) = store();
    // So kommt die erste Antwort an: Lücke davor, leerer Abschnitt entfällt.
    let first = vec![
        gap(0, 1),
        Update::RemoveChunk(ChunkIdentifier::new(0)),
        items(Some(1), 2),
        push(2, "Ich"),
    ];
    s.handle_linked_chunk_updates(thread(), first)
        .await
        .unwrap();
    assert_eq!(chunks(&s).await, [None, Some(1)]);
    let next = vec![items(Some(2), 3), push(3, "Schön")];
    s.handle_linked_chunk_updates(thread(), next).await.unwrap();
    assert_eq!(chunks(&s).await, [None, Some(1), Some(1)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn aeltere_nachrichten_ohne_gemeldeten_ersten_abschnitt() {
    let (_dir, s) = store();
    let older = vec![push(0, "Anfang")];
    s.handle_linked_chunk_updates(thread(), older)
        .await
        .unwrap();
    assert_eq!(chunks(&s).await, [Some(1)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn andere_luecken_bleiben_ein_fehler() {
    let (_dir, s) = store();
    // Ein fehlender späterer Abschnitt wird nicht erfunden.
    let wrong = vec![gap(4, 5)];
    assert!(
        s.handle_linked_chunk_updates(thread(), wrong)
            .await
            .is_err()
    );
    assert!(chunks(&s).await.is_empty());

    // Ist schon etwas gespeichert, kommt kein zweiter Anfang dazu.
    let some = vec![items(None, 7), push(7, "Ich")];
    s.handle_linked_chunk_updates(thread(), some).await.unwrap();
    let wrong = vec![gap(0, 8)];
    assert!(
        s.handle_linked_chunk_updates(thread(), wrong)
            .await
            .is_err()
    );
    assert_eq!(chunks(&s).await, [Some(1)]);
}
