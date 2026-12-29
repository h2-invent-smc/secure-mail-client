//! #215: Datenbank des Matrix-Chats neben der Hauptdatenbank: eigener
//! Schlüssel im Tresor, gemeinsame Sperre, Schlüsselerneuerung, Löschen.
//! Nur synthetische Daten.

use std::fs;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use tresor::{CHAT_DB_FILE, DB_FILE, Error, KdfParams, Vault};

fn passwort() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn tresor() -> (tempfile::TempDir, Arc<Vault>, String) {
    let t = tempfile::tempdir().unwrap();
    let pw = passwort();
    let v = Vault::create(&t.path().join("t"), &pw, KdfParams::MINIMUM).unwrap();
    (t, Arc::new(v), pw)
}

fn schreiben(v: &Vault, s: u64, wert: &str) -> Result<(), Error> {
    v.with_chat_conn(s, |c| {
        c.execute(
            "INSERT OR REPLACE INTO chat_state_kv VALUES ('k', ?1)",
            [wert.as_bytes()],
        )?;
        Ok(())
    })
}

fn lesen(v: &Vault, s: u64) -> String {
    v.with_chat_conn(s, |c| {
        let b: Vec<u8> = c.query_row("SELECT value FROM chat_state_kv", [], |r| r.get(0))?;
        Ok(String::from_utf8(b).unwrap())
    })
    .unwrap()
}

fn chat_datei(dir: &Path) -> bool {
    dir.join(CHAT_DB_FILE).exists()
}

#[test]
fn erst_beim_oeffnen_angelegt_und_an_die_sperre_gebunden() {
    let (_t, v, pw) = tresor();
    assert!(!chat_datei(v.dir()));
    assert!(!v.has_chat().unwrap());
    let alt = v.open_chat().unwrap();
    assert_eq!(v.open_chat().unwrap(), alt, "bleibt dieselbe Sitzung");
    schreiben(&v, alt, "synthetisch").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = fs::metadata(v.dir().join(CHAT_DB_FILE)).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
    }
    v.lock();
    assert!(!v.is_chat_session(alt));
    assert!(matches!(schreiben(&v, alt, "spät"), Err(Error::Locked)));
    assert!(matches!(v.open_chat(), Err(Error::Locked)));
    v.unlock(&pw).unwrap();
    assert!(matches!(schreiben(&v, alt, "spät"), Err(Error::Locked)));
    let neu = v.open_chat().unwrap();
    assert_ne!(neu, alt);
    assert!(matches!(schreiben(&v, alt, "spät"), Err(Error::Locked)));
    assert!(matches!(schreiben(&v, 0, "nie"), Err(Error::Locked)));
    assert_eq!(lesen(&v, neu), "synthetisch");
}

/// Eine lange Operation im Chat hält Mail nicht auf und umgekehrt.
#[test]
fn chat_und_mail_blockieren_einander_nicht() {
    let (_t, v, _) = tresor();
    let s = v.open_chat().unwrap();
    for chat_lang in [true, false] {
        let (drin, warte_drin) = mpsc::channel();
        let (fertig, warte_fertig) = mpsc::channel::<()>();
        let w = v.clone();
        let lang = std::thread::spawn(move || {
            let halt = || {
                drin.send(()).unwrap();
                warte_fertig.recv_timeout(Duration::from_secs(30)).unwrap();
            };
            if chat_lang {
                w.with_chat_conn(s, |c| {
                    let t = c.transaction()?;
                    t.execute(
                        "INSERT OR REPLACE INTO chat_state_kv VALUES ('l', x'00')",
                        [],
                    )?;
                    halt();
                    Ok(t.commit()?)
                })
            } else {
                w.with_conn(|_, _| {
                    halt();
                    Ok(())
                })
            }
        });
        warte_drin.recv().unwrap();
        // Hinge das andere am laufenden, liefe `recv_timeout` oben ab.
        if chat_lang {
            v.set_auto_lock_minutes(20).unwrap();
        } else {
            schreiben(&v, s, "frei").unwrap();
        }
        fertig.send(()).unwrap();
        lang.join().unwrap().unwrap();
    }
}

#[test]
fn sperre_wartet_auf_laufende_chat_operation() {
    let (_t, v, pw) = tresor();
    let s = v.open_chat().unwrap();
    let (drin, warte) = mpsc::channel();
    let w = v.clone();
    let lang = std::thread::spawn(move || {
        w.with_chat_conn(s, |c| {
            drin.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            c.execute("INSERT INTO chat_state_kv VALUES ('k', 'ganz')", [])?;
            Ok(())
        })
    });
    warte.recv().unwrap();
    v.lock();
    assert!(lang.is_finished() || lang.join().unwrap().is_ok());
    let wal = v.dir().join(format!("{CHAT_DB_FILE}-wal"));
    assert!(!wal.exists(), "Verbindung ist nach der Sperre geschlossen");
    v.unlock(&pw).unwrap();
    let s = v.open_chat().unwrap();
    v.with_chat_conn(s, |c| {
        let n: i64 = c.query_row("SELECT count(*) FROM chat_state_kv", [], |r| r.get(0))?;
        assert_eq!(n, 1);
        Ok(())
    })
    .unwrap();
}

/// Abbruch vor und nach dem Neuverschlüsseln; offen und geschlossen.
#[test]
fn erneuerung_mit_abbruch_behaelt_den_chat() {
    for stufe in [None, Some(11), Some(12), Some(1), Some(2)] {
        for offen in [true, false] {
            let (t, v, pw) = tresor();
            let s = v.open_chat().unwrap();
            schreiben(&v, s, "synthetisch").unwrap();
            if !offen {
                v.lock();
                v.unlock(&pw).unwrap();
            }
            v.set_rotation_fault(stufe);
            assert_eq!(v.rotate_key(&pw, None).is_ok(), stufe.is_none());
            v.set_rotation_fault(None);
            drop(v);
            let v = Vault::open(&t.path().join("t")).unwrap();
            for _ in 0..2 {
                v.unlock(&pw).unwrap();
                let s = v.open_chat().unwrap();
                assert_eq!(lesen(&v, s), "synthetisch", "{stufe:?} {offen}");
                // Danach gelingt die Erneuerung, auch bei offenem Chat.
                v.rotate_key(&pw, None).unwrap();
                assert_eq!(lesen(&v, s), "synthetisch", "{stufe:?} {offen}");
                v.lock();
            }
        }
    }
}

/// Alte Kopie von Chat samt altem Schlüssel öffnet den neuen Stand nicht.
#[test]
fn erneuerung_wechselt_den_chat_schluessel() {
    let (_t, v, pw) = tresor();
    let s = v.open_chat().unwrap();
    schreiben(&v, s, "alt").unwrap();
    v.lock();
    let datei = v.dir().join(CHAT_DB_FILE);
    let alt = fs::read(&datei).unwrap();
    v.unlock(&pw).unwrap();
    v.rotate_key(&pw, None).unwrap();
    v.lock();
    fs::write(&datei, &alt).unwrap();
    v.unlock(&pw).unwrap();
    assert!(matches!(v.open_chat(), Err(Error::CorruptHeader)));
    // Mail bleibt nutzbar, die Erneuerung auch, und der Chat lässt sich
    // löschen und neu anlegen.
    v.set_auto_lock_minutes(20).unwrap();
    v.rotate_key(&pw, None).unwrap();
    v.delete_chat().unwrap();
    let s = v.open_chat().unwrap();
    schreiben(&v, s, "neu").unwrap();
}

#[test]
fn loeschen_entfernt_schluessel_und_dateien() {
    let (_t, v, _) = tresor();
    let s = v.open_chat().unwrap();
    schreiben(&v, s, "synthetisch").unwrap();
    v.delete_chat().unwrap();
    assert!(!v.has_chat().unwrap());
    let reste: Vec<_> = fs::read_dir(v.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with(CHAT_DB_FILE))
        .collect();
    assert!(reste.is_empty(), "{reste:?}");
    assert!(matches!(schreiben(&v, s, "spät"), Err(Error::Locked)));
    v.delete_chat().unwrap();
}

/// Liegengebliebene oder fehlende Datei: Der Chat beginnt leer.
#[test]
fn rest_ohne_schluessel_und_fehlende_datei() {
    let (_t, v, pw) = tresor();
    fs::write(v.dir().join(CHAT_DB_FILE), b"rest").unwrap();
    fs::write(v.dir().join(format!("{CHAT_DB_FILE}-wal")), b"rest").unwrap();
    let s = v.open_chat().unwrap();
    schreiben(&v, s, "synthetisch").unwrap();
    v.lock();
    fs::remove_file(v.dir().join(CHAT_DB_FILE)).unwrap();
    v.unlock(&pw).unwrap();
    let s = v.open_chat().unwrap();
    schreiben(&v, s, "neu").unwrap();
    assert_eq!(lesen(&v, s), "neu");
}

#[test]
fn zuruecksetzen_entfernt_den_chat() {
    let (t, v, _) = tresor();
    let dir = t.path().join("t");
    v.open_chat().unwrap();
    v.lock();
    drop(v);
    for s in ["-wal", "-shm", "-journal"] {
        fs::write(dir.join(format!("{CHAT_DB_FILE}{s}")), b"rest").unwrap();
    }
    Vault::reset(&dir).unwrap();
    for e in fs::read_dir(&dir).unwrap() {
        let n = e.unwrap().file_name().into_string().unwrap();
        assert!(
            !n.starts_with(CHAT_DB_FILE) && !n.starts_with(DB_FILE),
            "{n}"
        );
    }
}
