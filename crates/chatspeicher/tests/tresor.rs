//! Schutzgrenze: Chat-Daten liegen nur im Tresor und folgen seiner Sperre.

use std::sync::Arc;

use chatspeicher::{CryptoStore, EventCacheStore, MediaStore, StateStore};
use matrix_sdk_base::StateStore as _;
use matrix_sdk_base::media::store::{IgnoreMediaRetentionPolicy, MediaStore as _};
use matrix_sdk_base::media::{MediaFormat, MediaRequestParameters};
use matrix_sdk_crypto::store::CryptoStore as _;
use ruma::{events::room::MediaSource, mxc_uri};
use tresor::{KdfParams, Vault};

const PROBE: &[u8] = b"Klartextprobe-Chat-4711";

fn password() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn setup() -> (tempfile::TempDir, Arc<Vault>, String) {
    let dir = tempfile::tempdir().unwrap();
    let pw = password();
    let v = Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM).unwrap();
    (dir, Arc::new(v), pw)
}

fn request() -> MediaRequestParameters {
    MediaRequestParameters {
        source: MediaSource::Plain(mxc_uri!("mxc://example.org/bild").to_owned()),
        format: MediaFormat::File,
    }
}

/// Legt in Zustand, Schlüsseln und Medien je einen Wert ab.
async fn fill(v: &Arc<Vault>) {
    let s = v.current_session().unwrap();
    StateStore::open(v.clone(), s)
        .set_custom_value(b"probe", PROBE.to_vec())
        .await
        .unwrap();
    CryptoStore::open(v.clone(), s)
        .set_custom_value("probe", PROBE.to_vec())
        .await
        .unwrap();
    MediaStore::open(v.clone(), s)
        .await
        .unwrap()
        .add_media_content(&request(), PROBE.to_vec(), IgnoreMediaRetentionPolicy::No)
        .await
        .unwrap();
}

async fn state_value(v: &Arc<Vault>) -> Option<Vec<u8>> {
    StateStore::open(v.clone(), v.current_session().unwrap())
        .get_custom_value(b"probe")
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn nichts_ausserhalb_des_tresors_und_kein_klartext() {
    let (dir, v, _) = setup();
    fill(&v).await;
    let mut names: Vec<_> = std::fs::read_dir(v.dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .collect();
    names.sort();
    // Bei offener Datenbank, also samt WAL.
    assert!(names.iter().any(|p| p.to_string_lossy().ends_with("-wal")));
    for p in &names {
        let data = std::fs::read(p).unwrap();
        assert!(!data.windows(PROBE.len()).any(|w| w == PROBE), "{p:?}");
        assert!(!p.to_string_lossy().contains("matrix"), "{p:?}");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn nach_der_sperre_kein_zugriff_auch_nicht_nach_erneutem_entsperren() {
    let (_dir, v, pw) = setup();
    fill(&v).await;
    let old = v.current_session().unwrap();
    let state = StateStore::open(v.clone(), old);
    let crypto = CryptoStore::open(v.clone(), old);
    let events = EventCacheStore::open(v.clone(), old);

    for relock in [false, true] {
        if relock {
            v.unlock(&pw).unwrap();
        } else {
            v.lock();
        }
        assert!(state.get_custom_value(b"probe").await.is_err());
        assert!(state.set_custom_value(b"spaet", vec![1]).await.is_err());
        assert!(crypto.get_custom_value("probe").await.is_err());
        assert!(crypto.set_custom_value("spaet", vec![1]).await.is_err());
        use matrix_sdk_base::event_cache::store::EventCacheStore as _;
        assert!(events.clear_all_events(None).await.is_err());
    }

    // Die neue Sitzung sieht die alten Daten und nichts Verspätetes.
    assert_eq!(state_value(&v).await.as_deref(), Some(PROBE));
    let state = StateStore::open(v.clone(), v.current_session().unwrap());
    assert_eq!(state.get_custom_value(b"spaet").await.unwrap(), None);
}

/// Viele Schreibvorgänge laufen, während gesperrt wird: Jeder endet ganz oder
/// gar nicht, die Sperre wartet nicht auf die übrigen.
#[tokio::test(flavor = "multi_thread")]
async fn sperre_waehrend_vieler_schreibvorgaenge() {
    let (_dir, v, pw) = setup();
    let state = StateStore::open(v.clone(), v.current_session().unwrap());
    let tasks: Vec<_> = (0..200u32)
        .map(|i| {
            let state = state.clone();
            tokio::spawn(async move {
                let ok = state
                    .set_custom_value(&i.to_be_bytes(), vec![7; 4096])
                    .await
                    .is_ok();
                (i, ok)
            })
        })
        .collect();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let locker = v.clone();
    tokio::task::spawn_blocking(move || locker.lock())
        .await
        .unwrap();
    let mut written = Vec::new();
    for t in tasks {
        let (i, ok) = t.await.unwrap();
        if ok {
            written.push(i);
        }
    }
    v.unlock(&pw).unwrap();
    let state = StateStore::open(v.clone(), v.current_session().unwrap());
    for i in 0..200u32 {
        let found = state.get_custom_value(&i.to_be_bytes()).await.unwrap();
        assert_eq!(found.is_some(), written.contains(&i), "Eintrag {i}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn schluesselerneuerung_behaelt_chat_daten() {
    let (_dir, v, pw) = setup();
    fill(&v).await;
    v.rotate_key(&pw, None).unwrap();
    assert_eq!(state_value(&v).await.as_deref(), Some(PROBE));
    v.lock();
    v.unlock(&pw).unwrap();
    assert_eq!(state_value(&v).await.as_deref(), Some(PROBE));
}

#[tokio::test(flavor = "multi_thread")]
async fn loeschen_entfernt_alles_vom_chat_und_sonst_nichts() {
    let (_dir, v, _) = setup();
    v.set_auto_lock_minutes(30).unwrap();
    assert!(chatspeicher::is_empty(&v).unwrap());
    fill(&v).await;
    assert!(!chatspeicher::is_empty(&v).unwrap());
    chatspeicher::clear(&v).unwrap();
    assert!(chatspeicher::is_empty(&v).unwrap());
    assert_eq!(state_value(&v).await, None);
    assert_eq!(v.auto_lock_minutes().unwrap(), 30);
}

#[tokio::test(flavor = "multi_thread")]
async fn geschlossener_speicher_weist_ab_bis_er_wieder_offen_ist() {
    let (_dir, v, _) = setup();
    fill(&v).await;
    let state = StateStore::open(v.clone(), v.current_session().unwrap());
    state.close().await.unwrap();
    assert!(state.get_custom_value(b"probe").await.is_err());
    state.reopen().await.unwrap();
    assert!(state.get_custom_value(b"probe").await.unwrap().is_some());
}

/// Ein Tresor aus der Zeit vor dem Chat erhält die Tabellen beim Entsperren.
#[tokio::test(flavor = "multi_thread")]
async fn aelterer_tresor_wird_erweitert() {
    let (_dir, v, pw) = setup();
    v.set_auto_lock_minutes(30).unwrap();
    v.with_conn(|c, _| {
        let names: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name GLOB 'chat_*'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        c.execute_batch("PRAGMA foreign_keys = OFF;")?;
        for n in names {
            c.execute_batch(&format!("DROP TABLE \"{n}\";"))?;
        }
        c.execute_batch("PRAGMA user_version = 26;")?;
        Ok(())
    })
    .unwrap();
    v.lock();
    v.unlock(&pw).unwrap();
    fill(&v).await;
    assert_eq!(state_value(&v).await.as_deref(), Some(PROBE));
    assert_eq!(v.auto_lock_minutes().unwrap(), 30);
}
