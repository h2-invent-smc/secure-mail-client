//! Prüfreihe des Matrix-SDK für Speicher, ausgeführt gegen den Tresor. Dieselben
//! Tests durchläuft der Speicher, den das SDK selbst mitliefert.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use tempfile::TempDir;
use tresor::{KdfParams, Vault};

type Vaults = Mutex<HashMap<String, (TempDir, Arc<Vault>)>>;
static VAULTS: LazyLock<Vaults> = LazyLock::new(Default::default);

/// Tresor je Name; `fresh` legt ihn neu an.
fn vault(name: &str, fresh: bool) -> Arc<Vault> {
    let mut all = VAULTS.lock().unwrap();
    if fresh {
        all.remove(name);
    }
    let (_, v) = all.entry(name.to_owned()).or_insert_with(|| {
        let mut pw = [0u8; 16];
        getrandom::fill(&mut pw).unwrap();
        let pw: String = pw.iter().map(|b| format!("{b:02x}")).collect();
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM).unwrap();
        (dir, Arc::new(v))
    });
    v.clone()
}

fn new_vault() -> (Arc<Vault>, u64) {
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).unwrap();
    let v = vault(&format!("{id:?}"), true);
    let session = v.current_session().unwrap();
    (v, session)
}

mod crypto {
    use matrix_sdk_crypto::{cryptostore_integration_tests, cryptostore_integration_tests_time};

    async fn get_store(name: &str, _: Option<&str>, clear: bool) -> crate::CryptoStore {
        let v = super::vault(name, clear);
        let session = v.current_session().unwrap();
        crate::CryptoStore::open(v, session)
    }

    cryptostore_integration_tests!();
    cryptostore_integration_tests_time!();
}

mod state {
    use matrix_sdk_base::{StateStore, statestore_integration_tests, store::StoreError};

    async fn get_store() -> Result<impl StateStore, StoreError> {
        let (v, session) = super::new_vault();
        Ok(crate::StateStore::open(v, session))
    }

    statestore_integration_tests!();
}

mod event_cache {
    use matrix_sdk_base::{
        event_cache::store::EventCacheStoreError, event_cache_store_integration_tests,
        event_cache_store_integration_tests_time,
    };

    async fn get_event_cache_store() -> Result<crate::EventCacheStore, EventCacheStoreError> {
        let (v, session) = super::new_vault();
        Ok(crate::EventCacheStore::open(v, session))
    }

    event_cache_store_integration_tests!();
    event_cache_store_integration_tests_time!();
}

mod media {
    use matrix_sdk_base::{
        media::store::MediaStoreError, media_store_inner_integration_tests,
        media_store_integration_tests, media_store_integration_tests_time,
    };

    async fn get_media_store() -> Result<crate::MediaStore, MediaStoreError> {
        let (v, session) = super::new_vault();
        Ok(crate::MediaStore::open(v, session).await?)
    }

    media_store_integration_tests!();
    media_store_integration_tests_time!();
    media_store_inner_integration_tests!();
}
