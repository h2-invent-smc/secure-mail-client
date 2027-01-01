//! Zugriff auf einen echten Schlüsselbund unter Linux. Er fehlt in der
//! üblichen Testumgebung, deshalb nur auf Aufforderung:
//! `dbus-run-session -- sh -c 'echo test | gnome-keyring-daemon --unlock
//! --components=secrets && cargo test -p mailkern --test schluesselbund --
//! --ignored'`
#![cfg(target_os = "linux")]

use mailkern::credentials::{CredentialKey, CredentialStore, SystemKeyring};

#[test]
#[ignore = "braucht einen Schlüsselbund"]
fn passwort_speichern_ersetzen_loeschen() {
    assert!(SystemKeyring::available());
    let url = url::Url::parse("https://relay.example.org/").unwrap();
    let key = CredentialKey::relay(&url);
    let load = || SystemKeyring.load(&key).unwrap().map(|p| p.to_string());
    SystemKeyring.remove(&key).unwrap();
    assert_eq!(load(), None, "ohne Eintrag kein Fehler");

    SystemKeyring.store(&key, "erstes").unwrap();
    SystemKeyring.store(&key, "zweites-ä").unwrap();
    assert_eq!(
        load().as_deref(),
        Some("zweites-ä"),
        "ersetzt, nicht doppelt"
    );

    SystemKeyring.remove(&key).unwrap();
    assert_eq!(load(), None);
    SystemKeyring.remove(&key).unwrap();
}
