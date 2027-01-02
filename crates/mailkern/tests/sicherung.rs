//! Etappe 16: Sicherung und Wiederherstellung (getrennt verschlüsselt,
//! eigenes Wiederherstellungsgeheimnis, Sendeaufträge bleiben angehalten).
//! Nur synthetische Daten; Schlüssel und Passwörter entstehen je Testlauf.

use std::sync::Arc;

use mailkern::Error;
use mailkern::account::{self, NewAccount, Security, Server};
use mailkern::backup;
use mailkern::dav::{self, ical, store as dstore};
use mailkern::drafts::{self, DraftData, ReplyMeta};
use mailkern::openpgp::keystore;
use mailkern::send::{self, Outgoing, Status};
use mailkern::store::{self, Db, VaultDb};
use mailkern::{favorites, labels, macros, rules, sip};
use sequoia_openpgp::cert::prelude::*;
use sequoia_openpgp::serialize::SerializeInto;
use tresor::{KdfParams, Vault};

const NOW: i64 = 1_796_893_200;

fn restore(
    c: &mut rusqlite::Connection,
    secret: &str,
    data: &[u8],
    now: i64,
) -> mailkern::Result<backup::Contents> {
    backup::open(secret, data)?.restore(c, now)
}

fn tresor() -> (tempfile::TempDir, VaultDb) {
    let tmp = tempfile::tempdir().unwrap();
    let vault = Arc::new(
        Vault::create(
            &tmp.path().join("t"),
            &testserver::random_secret(),
            KdfParams::RECOMMENDED,
        )
        .unwrap(),
    );
    (tmp, VaultDb::new(vault).unwrap())
}

fn konto(db: &VaultDb, email: &str) -> account::Account {
    let s = |h: &str| Server {
        host: h.into(),
        port: 993,
        security: Security::Tls,
    };
    db.run(|c| {
        account::create(
            c,
            NewAccount {
                name: "Alice".into(),
                email: email.into(),
                username: email.into(),
                imap: s("imap.example.org"),
                smtp: s("smtp.example.org"),
            },
        )
    })
    .unwrap()
}

fn schluessel(uid: &str) -> Cert {
    CertBuilder::general_purpose(Some(uid))
        .generate()
        .unwrap()
        .0
}

/// Tresor mit allem, was gesichert werden soll.
fn befuellt() -> (tempfile::TempDir, VaultDb, account::Account) {
    let (t, db) = tresor();
    let a = konto(&db, "alice@example.org");
    db.run(|c| account::set_signature(c, &a.id, "Gruß, Alice"))
        .unwrap();
    let eigen = schluessel("Alice <alice@example.org>");
    let fremd = schluessel("Bob <bob@example.org>");
    db.run(|c| {
        keystore::import(c, &eigen.as_tsk().to_vec().unwrap(), None, Some(&a.id))?;
        keystore::import(c, &fremd.to_vec().unwrap(), None, None)
    })
    .unwrap();
    let draft = db
        .run(|c| {
            drafts::insert(
                c,
                &a.id,
                &DraftData {
                    to: "bob@example.org".into(),
                    subject: "Vertraulicher Entwurf".into(),
                    body: "Geheimer Entwurfstext".into(),
                    encrypt: true,
                    sign: true,
                    ..Default::default()
                },
                &ReplyMeta::default(),
            )
        })
        .unwrap();
    let att = db
        .run(|c| drafts::add_attachment(c, &a.id, "Plan.pdf", b"%PDF-1.4 Plan"))
        .unwrap();
    db.run(|c| drafts::bind_attachments(c, &a.id, draft, &[att.id]))
        .unwrap();
    db.run(|c| {
        send::enqueue(
            c,
            &a.id,
            &Outgoing {
                raw: b"Subject: Wartend\r\n\r\nWartender Text\r\n".to_vec(),
                env_from: "alice@example.org".into(),
                env_to: vec!["bob@example.org".into()],
                subject: "Wartend".into(),
                store_copy: true,
            },
        )
    })
    .unwrap();

    // Kalender nur auf diesem Gerät mit einem Termin.
    db.run(|c| dstore::set_local(c, true)).unwrap();
    let cal = db
        .run(|c| {
            let all = dstore::list_collections(c)?;
            let id = all
                .iter()
                .find(|x| x.local && x.kind == "calendar")
                .unwrap()
                .id;
            dstore::collection(c, id)
        })
        .unwrap();
    let ev = ical::new_event(
        "u1@secure-mail-client",
        &ical::EventInput {
            summary: "Zahnarzt".into(),
            location: String::new(),
            description: String::new(),
            timing: ical::Timing::Timed {
                start: NOW,
                end: NOW + 3600,
            },
        },
        0,
    )
    .unwrap();
    dav::create_local(&db, &cal, "u1", &ev).unwrap();

    // Kontakt im Adressbuch auf diesem Gerät.
    db.run(|c| {
        c.execute(
            "INSERT INTO dav_items (collection_id, href, raw, title)
             SELECT c.id, 'k1', 'BEGIN:VCARD', 'Nachbarin' FROM dav_collections c
             JOIN dav_accounts a ON a.id = c.account_id
             WHERE a.local = 1 AND c.kind = 'addressbook'",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    // DAV-Konto mit Server: ein vorgemerkter und ein abgeglichener Eintrag.
    db.run(|c| {
        let acc = dstore::create_account(c, "Arbeit", "https://dav.example.org/", "alice")?;
        c.execute(
            "INSERT INTO dav_collections (account_id, kind, href, name) VALUES (?1, 'calendar', '/cal/', 'Team')",
            [&acc.id],
        )?;
        let coll = c.last_insert_rowid();
        c.execute(
            "INSERT INTO dav_items (collection_id, href, etag, raw, title, pending)
             VALUES (?1, '/cal/a.ics', '\"1\"', 'BEGIN:VCALENDAR', 'Vorgemerkt', 'update'),
                    (?1, '/cal/b.ics', '\"2\"', 'BEGIN:VCALENDAR', 'Abgeglichen', NULL)",
            [coll],
        )?;
        Ok(())
    })
    .unwrap();
    (t, db, a)
}

#[test]
fn ohne_geheimnis_keine_sicherung() {
    let (_t, db, _a) = befuellt();
    assert!(!db.run(|c| backup::has_secret(c)).unwrap());
    assert!(matches!(
        db.run(|c| backup::create(c, NOW, None)),
        Err(Error::InvalidInput(_))
    ));
}

#[test]
fn sichern_zuruecksetzen_wiederherstellen() {
    let (_t, db, alt) = befuellt();
    let secret = db.run(|c| backup::new_secret(c)).unwrap();
    assert!(db.run(|c| backup::has_secret(c)).unwrap());
    let (file, inhalt) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    assert_eq!(db.run(|c| backup::last_backup(c)).unwrap(), Some(NOW));
    assert_eq!(
        inhalt,
        backup::Contents {
            accounts: 0,
            keys: 2,
            local_drafts: 1,
            outbox: 1,
            dav_items: 1, // Kontakt auf diesem Gerät
            local_events: 1,
            settings: true,
            ..Default::default()
        }
    );
    for klartext in [
        &b"Geheimer Entwurfstext"[..],
        b"Wartender Text",
        b"%PDF-1.4",
        b"alice@example.org",
        b"Nachbarin",
    ] {
        assert!(
            !file.windows(klartext.len()).any(|w| w == klartext),
            "kein Klartext in der Sicherung"
        );
    }

    // Neuer, leerer Tresor: Ohne das Konto kommt nur, was nicht an ihm hängt.
    let (_t2, neu) = tresor();
    let r = neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    assert_eq!(r.missing_accounts, ["alice@example.org"]);
    assert_eq!(
        (r.accounts, r.keys, r.drafts, r.outbox, r.dav_items),
        (0, 1, 0, 0, 1)
    );
    assert!(neu.run(|c| account::list(c)).unwrap().is_empty());
    // Konto eingerichtet, noch einmal: jetzt kommt der Rest.
    let k = konto(&neu, "Alice@example.org");
    assert_ne!(k.id, alt.id);
    let r = neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    assert!(r.missing_accounts.is_empty());
    assert_eq!(
        (r.keys, r.drafts, r.attachments, r.outbox, r.dav_items),
        (1, 0, 0, 1, 0)
    );
    assert_eq!(
        neu.run(|c| account::signature(c, &k.id)).unwrap(),
        "Gruß, Alice"
    );
    // Privater Schlüssel gehört wieder zum Konto.
    let keys = neu.run(|c| keystore::list(c)).unwrap();
    assert_eq!(keys.len(), 2);
    assert!(
        keys.iter()
            .any(|x| x.secret && x.account_id.as_deref() == Some(k.id.as_str()))
    );
    // Entwürfe gehören nicht zur Sicherung, auch nicht ihre Anhänge.
    assert!(neu.run(|c| drafts::list(c, &k.id)).unwrap().is_empty());
    let klar = tresor::backup::open(&secret, &file).unwrap();
    for verboten in [&b"Geheimer Entwurfstext"[..], b"Plan.pdf", b"%PDF-1.4"] {
        assert!(!klar.windows(verboten.len()).any(|w| w == verboten));
    }
    // Sendeauftrag bleibt angehalten: nicht in der Warteschlange.
    let out = neu.run(|c| send::list(c, &k.id)).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].status, Status::Unclear);
    assert_eq!(out[0].error.as_deref(), Some(backup::RESTORED_NOTE));
    assert!(neu.run(|c| send::queued(c, &k.id)).unwrap().is_empty());
    // Erst nach ausdrücklicher Bestätigung wieder in der Warteschlange.
    neu.run(|c| send::requeue(c, &k.id, out[0].id)).unwrap();
    assert_eq!(neu.run(|c| send::queued(c, &k.id)).unwrap().len(), 1);
    // Das Adressbuch auf diesem Gerät ist zurück, Termine und Serverkalender
    // nicht.
    let titel: Vec<String> = neu
        .run(|c| {
            let mut st = c.prepare("SELECT title FROM dav_items")?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(v)
        })
        .unwrap();
    assert_eq!(titel, ["Nachbarin"]);
    assert_eq!(neu.run(|c| dstore::list_accounts(c)).unwrap().len(), 0);
    assert!(neu.run(|c| dstore::local_active(c)).unwrap());

    // Zweites Wiederherstellen legt nichts doppelt an.
    let r2 = neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    assert_eq!(
        (r2.accounts, r2.keys, r2.drafts, r2.outbox, r2.dav_items),
        (0, 0, 0, 0, 0)
    );
    assert!(r2.skipped >= 4);
    assert_eq!(neu.run(|c| send::list(c, &k.id)).unwrap().len(), 1);
}

#[test]
fn vorhandenes_konto_wird_zugeordnet() {
    let (_t, db, _a) = befuellt();
    let secret = db.run(|c| backup::new_secret(c)).unwrap();
    let (file, _) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    // Nach dem Zurücksetzen wurde das Konto schon neu eingerichtet.
    let (_t2, neu) = tresor();
    let k = konto(&neu, "Alice@Example.org");
    let r = neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    assert_eq!(r.accounts, 0);
    assert_eq!(neu.run(|c| account::list(c)).unwrap().len(), 1);
    assert_eq!(neu.run(|c| send::list(c, &k.id)).unwrap().len(), 1);
}

#[test]
fn falsches_geheimnis_und_veraenderte_datei() {
    let (_t, db, _a) = befuellt();
    let secret = db.run(|c| backup::new_secret(c)).unwrap();
    let (file, _) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    let (_t2, neu) = tresor();
    let leer = |db: &VaultDb| db.run(|c| account::list(c)).unwrap().is_empty();

    let anderes = tresor::backup::new_secret().unwrap();
    assert!(matches!(
        neu.run(|c| restore(c, &anderes, &file, NOW)),
        Err(Error::BackupSecret)
    ));
    let mut bad = file.clone();
    let mitte = bad.len() / 2;
    bad[mitte] ^= 0x40;
    assert!(matches!(
        neu.run(|c| restore(c, &secret, &bad, NOW)),
        Err(Error::BackupSecret)
    ));
    assert!(matches!(
        neu.run(|c| restore(c, &secret, b"keine Sicherung", NOW)),
        Err(Error::BackupFormat)
    ));
    assert!(matches!(
        neu.run(|c| restore(c, "zu kurz", &file, NOW)),
        Err(Error::InvalidInput(_))
    ));
    assert!(leer(&neu), "nichts übernommen");

    // Gültig verschlüsselt, aber unsinniger Inhalt: abgelehnt, nichts übernommen.
    for inhalt in [
        &b"\x05\x00\x00\x00{}"[..],
        b"\xff\xff\xff\x7f{}",
        b"\x02\x00\x00\x00{}",
    ] {
        let f = tresor::backup::seal(&secret, inhalt).unwrap();
        assert!(matches!(
            neu.run(|c| restore(c, &secret, &f, NOW)),
            Err(Error::BackupFormat)
        ));
    }
    assert!(leer(&neu));
}

#[test]
fn neues_geheimnis_alte_sicherung_bleibt_lesbar() {
    let (_t, db, _a) = befuellt();
    let alt = db.run(|c| backup::new_secret(c)).unwrap();
    let (file, _) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    let neu_s = db.run(|c| backup::new_secret(c)).unwrap();
    assert_ne!(*alt, *neu_s);
    let (file2, _) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    let (_t2, ziel) = tresor();
    assert!(matches!(
        ziel.run(|c| restore(c, &alt, &file2, NOW)),
        Err(Error::BackupSecret)
    ));
    ziel.run(|c| restore(c, &alt, &file, NOW)).unwrap();
}

#[test]
fn dateiname_mit_datum() {
    assert_eq!(
        backup::file_name(NOW, &jiff::tz::TimeZone::UTC),
        "Sicherung-2026-12-10.smcsicherung"
    );
}

// ------------------------------------------- Einstellungen, Regeln, Makros

fn ordner(db: &VaultDb, account: &str, id: i64, name: &str, art: Option<&str>) {
    db.run(|c| {
        c.execute(
            "INSERT INTO folders (id, account_id, name, delimiter, special_use, uidvalidity)
             VALUES (?1, ?2, ?3, '/', ?4, 7)",
            rusqlite::params![id, account, name, art],
        )?;
        Ok(())
    })
    .unwrap();
}

fn ordner_id(db: &VaultDb, account: &str, name: &str) -> i64 {
    db.run(|c| {
        Ok(c.query_row(
            "SELECT id FROM folders WHERE account_id = ?1 AND name = ?2",
            [account, name],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn wert(db: &VaultDb, key: &str) -> Option<String> {
    db.run(|c| store::get_setting(c, key)).unwrap()
}

/// `befuellt` mit allen Einstellungen. Ordnernummern weit weg von denen, die
/// ein neuer Tresor vergibt.
fn eingerichtet() -> (tempfile::TempDir, VaultDb, account::Account) {
    let (t, db, a) = befuellt();
    ordner(&db, &a.id, 70, "INBOX", Some("inbox"));
    ordner(&db, &a.id, 71, "Spam", Some("junk"));
    ordner(&db, &a.id, 72, "Rechnungen", None);
    db.run(|c| {
        let l = labels::create(c, "Buchhaltung")?;
        labels::set_color(c, &l.keyword, Some("green"))?;
        let regel = |v: serde_json::Value| serde_json::from_value::<rules::Rule>(v).unwrap();
        rules::save(
            c,
            regel(serde_json::json!({
                "name": "Rechnungen ablegen", "enabled": true, "match": "all",
                "conditions": [
                    {"field": "account", "value": a.id},
                    {"field": "folder", "value": "70"},
                    {"field": "subject", "value": "Rechnung"}
                ],
                "actions": [{"kind": "label", "keyword": l.keyword}, {"kind": "move", "folderId": 72}]
            })),
        )?;
        rules::save(
            c,
            regel(serde_json::json!({
                "name": "Werbung", "enabled": false, "match": "any",
                "conditions": [
                    {"field": "account", "value": a.id},
                    {"field": "from", "value": "werbung@example.com"}
                ],
                "actions": [{"kind": "spam"}]
            })),
        )?;
        macros::save(
            c,
            serde_json::from_value(serde_json::json!({
                "name": "Rechnung erledigen",
                "steps": [
                    {"kind": "reply", "text": "Danke"},
                    {"kind": "forward", "to": ["buchhaltung@example.org"], "text": ""},
                    {"kind": "move", "folderId": 72}
                ]
            }))
            .unwrap(),
        )?;
        favorites::set(
            c,
            &[favorites::Favorite {
                account_id: a.id.clone(),
                folder_id: 72,
            }],
        )?;
        favorites::set_color(c, &a.id, Some("purple"))?;
        for (k, v) in [
            ("ui.flag_color", "blue"),
            ("ui.conversation_view", "1"),
            ("calendar.default_view", "week"),
            ("auto_encrypt", "0"),
            ("search_encrypted", "1"),
            ("phone.e2e", "[\"kontakt-1\"]"),
            // Nie in der Sicherung:
            ("sip.account", "{\"geheim\":\"telefonanmeldung\"}"),
            ("chat.account", "{\"geheim\":\"chatanmeldung\"}"),
            ("chat_db_key", "chatschluessel"),
            ("meetling", "{\"geheim\":\"meetlinganmeldung\"}"),
            ("relay_managed", "{\"geheim\":\"relayvorgabe\"}"),
        ] {
            store::set_setting(c, k, v)?;
        }
        sip::add_history(
            c,
            vec![sip::HistoryEntry {
                incoming: true,
                number: "+49301234567".into(),
                remote_name: None,
                at: NOW,
                seconds: 5,
                outcome: "answered".into(),
            }],
        )
    })
    .unwrap();
    (t, db, a)
}

#[test]
fn einstellungen_regeln_makros_nach_neuinstallation() {
    let (_t, db, a) = eingerichtet();
    let secret = db.run(|c| backup::new_secret(c)).unwrap();
    let app = serde_json::json!({"ui": {"theme": "dark"}});
    let (file, inhalt) = db
        .run(|c| backup::create(c, NOW, Some(app.clone())))
        .unwrap();
    assert_eq!(
        (inhalt.labels, inhalt.rules, inhalt.macros, inhalt.settings),
        (1, 2, 1, true)
    );

    // Neu installiert, Konto wieder eingerichtet, noch nie abgeglichen.
    let (_t2, neu) = tresor();
    let k = konto(&neu, &a.email);
    let offen = backup::open(&secret, &file).unwrap();
    assert_eq!(offen.app(), Some(&app));
    let r = neu.run(|c| offen.restore(c, NOW)).unwrap();
    assert_eq!((r.labels, r.rules, r.macros), (1, 2, 1));
    assert!(r.not_restored.is_empty(), "{:?}", r.not_restored);

    let ziel = ordner_id(&neu, &k.id, "Rechnungen");
    assert_ne!(ziel, 72, "Nummer wurde neu vergeben");
    let regeln = neu.run(|c| rules::list(c)).unwrap();
    assert_eq!(regeln[0].name, "Rechnungen ablegen");
    assert_eq!(
        regeln[0].actions[1],
        rules::Action::Move { folder_id: ziel }
    );
    assert_eq!(
        regeln[0].conditions[1].value,
        ordner_id(&neu, &k.id, "INBOX").to_string()
    );
    assert!(regeln[0].enabled && !regeln[1].enabled);
    let makros = neu.run(|c| macros::list(c)).unwrap();
    assert_eq!(makros[0].steps[2], macros::Step::Move { folder_id: ziel });
    // Der erste Abgleich gilt weiter als erster: Regeln laufen nicht über
    // den Altbestand.
    assert_eq!(neu.run(|c| store::inbox_mark(c, &k.id)).unwrap(), None);

    let l = neu.run(|c| labels::list(c)).unwrap();
    assert_eq!(l, db.run(|c| labels::list(c)).unwrap());
    assert_eq!(l[0].color.as_deref(), Some("green"));
    assert_eq!(neu.run(|c| favorites::list(c)).unwrap()[0].folder_id, ziel);
    assert_eq!(neu.run(|c| favorites::colors(c)).unwrap()[&k.id], "purple");
    for (key, v) in [
        ("ui.flag_color", "blue"),
        ("ui.conversation_view", "1"),
        ("calendar.default_view", "week"),
        ("auto_encrypt", "0"),
        ("search_encrypted", "1"),
        ("phone.e2e", "[\"kontakt-1\"]"),
    ] {
        assert_eq!(wert(&neu, key).as_deref(), Some(v), "{key}");
    }
    assert_eq!(neu.run(|c| sip::history(c)).unwrap().len(), 1);

    assert_eq!(regeln[0].accounts(), [k.id.as_str()]);

    // Ein zweites Mal: nichts doppelt.
    let r = neu.run(|c| offen.restore(c, NOW)).unwrap();
    assert_eq!((r.labels, r.rules, r.macros), (0, 0, 0));
    assert_eq!(neu.run(|c| rules::list(c)).unwrap().len(), 2);
    assert_eq!(neu.run(|c| macros::list(c)).unwrap().len(), 1);
    assert_eq!(neu.run(|c| favorites::list(c)).unwrap().len(), 1);
    assert_eq!(neu.run(|c| sip::history(c)).unwrap().len(), 1);
}

#[test]
fn anmeldungen_und_geheimnisse_fehlen_in_der_sicherung() {
    let (_t, db, _a) = eingerichtet();
    let secret = db.run(|c| backup::new_secret(c)).unwrap();
    let (file, _) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    let klar = tresor::backup::open(&secret, &file).unwrap();
    let text = String::from_utf8_lossy(&klar);
    assert!(text.contains("Rechnung erledigen"), "Klartext lesbar");
    for verboten in [
        "telefonanmeldung",
        "chatanmeldung",
        "chatschluessel",
        "meetlinganmeldung",
        "relayvorgabe",
        "imap.example.org",
        "dav.example.org",
        "Zahnarzt",
        secret.as_str(),
    ] {
        assert!(!text.contains(verboten), "{verboten}");
    }
    let (_t2, neu) = tresor();
    neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    for k in [
        "sip.account",
        "chat.account",
        "chat_db_key",
        "meetling",
        "relay_managed",
    ] {
        assert_eq!(wert(&neu, k), None, "{k}");
    }
}

#[test]
fn vorhandene_einstellungen_bleiben_fehlende_ordner_werden_genannt() {
    let (_t, db, _a) = eingerichtet();
    let secret = db.run(|c| backup::new_secret(c)).unwrap();
    let (file, _) = db.run(|c| backup::create(c, NOW, None)).unwrap();
    // Konto schon neu eingerichtet und abgeglichen; „Rechnungen“ fehlt.
    let (_t2, neu) = tresor();
    let k = konto(&neu, "alice@example.org");
    ordner(&neu, &k.id, 1, "INBOX", Some("inbox"));
    ordner(&neu, &k.id, 2, "Spam", Some("junk"));
    neu.run(|c| {
        c.execute(
            "INSERT INTO messages (account_id, folder_id, uid, size, state) VALUES (?1, 1, 1, 1, 'ok')",
            [&k.id],
        )?;
        labels::create(c, "Buchhaltung")?;
        store::set_setting(c, "ui.flag_color", "green")?;
        favorites::set_color(c, &k.id, Some("blue"))
    })
    .unwrap();

    let r = neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    assert_eq!(
        r.not_restored,
        [
            "Regel „Rechnungen ablegen“",
            "Makro „Rechnung erledigen“",
            "Einstellung „Verschlüsselte Nachrichten durchsuchbar machen“"
        ]
    );
    assert_eq!((r.labels, r.rules, r.macros), (0, 1, 0));
    // Die Regel „Werbung“ gilt jetzt für das vorhandene Konto.
    let regeln = neu.run(|c| rules::list(c)).unwrap();
    assert_eq!(regeln.len(), 1);
    assert_eq!(regeln[0].accounts(), [k.id.as_str()]);
    assert_eq!(wert(&neu, "ui.flag_color").as_deref(), Some("green"));
    assert_eq!(neu.run(|c| favorites::colors(c)).unwrap()[&k.id], "blue");
    assert_eq!(neu.run(|c| labels::list(c)).unwrap()[0].color, None);
    // Klartextkopien nie in einem benutzten Tresor einschalten.
    assert_eq!(wert(&neu, "search_encrypted"), None);
    assert_eq!(
        neu.run(|c| account::signature(c, &k.id)).unwrap(),
        "Gruß, Alice"
    );
}

#[test]
fn sicherung_aus_aelterer_fassung() {
    let secret = tresor::backup::new_secret().unwrap();
    let json = serde_json::json!({
        "format": 1, "created": NOW, "keys": [], "outbox": [],
        "drafts": [{
            "account_id": "0123456789abcdef0123456789abcdef", "to": "", "cc": "", "bcc": "",
            "subject": "Alt", "body": "Text", "html": null, "encrypt": true, "sign": true,
            "protected": false, "in_reply_to": null, "refs": "", "created": NOW, "updated": NOW,
            "attachments": [{
                "name": "Plan.pdf", "mime": "application/pdf", "data": { "off": 0, "len": 8 }
            }]
        }],
        "accounts": [{
            "id": "0123456789abcdef0123456789abcdef", "name": "Alice",
            "email": "alice@example.org", "username": "alice",
            "imap_host": "imap.example.org", "imap_port": 993, "imap_security": "tls",
            "smtp_host": "smtp.example.org", "smtp_port": 465, "smtp_security": "tls",
            "signature": "", "sync_minutes": 5
        }],
        "dav_accounts": [{
            "id": "alt", "name": "Arbeit", "url": "https://dav.example.org/",
            "username": "alice", "local": false, "active": true, "sync_minutes": 10
        }],
        "collections": [{
            "account_id": "alt", "kind": "calendar", "href": "/cal/", "name": "Team",
            "color": null, "enabled": true, "items": [{
                "href": "/cal/a.ics", "etag": "1", "raw": "BEGIN:VCALENDAR", "title": "Vorgemerkt",
                "subtitle": "", "start_at": null, "end_at": null, "recurring": false,
                "conflict_raw": null, "pending": "update", "base_raw": null,
                "pending_error": null, "server_gone": false
            }]
        }]
    })
    .to_string();
    let mut klar = (json.len() as u32).to_le_bytes().to_vec();
    klar.extend_from_slice(json.as_bytes());
    klar.extend_from_slice(b"%PDF-1.4");
    let file = tresor::backup::seal(&secret, &klar).unwrap();
    let (_t, neu) = tresor();
    let r = neu.run(|c| restore(c, &secret, &file, NOW)).unwrap();
    assert_eq!(
        (r.accounts, r.drafts, r.dav_items, r.settings),
        (1, 1, 1, false)
    );
    // Entwürfe mit Anhang aus älteren Sicherungen kommen weiter zurück.
    let id = "0123456789abcdef0123456789abcdef";
    let ds = neu.run(|c| drafts::list(c, id)).unwrap();
    let d = neu.run(|c| drafts::get(c, id, ds[0].id)).unwrap();
    assert_eq!(d.data.body, "Text");
    assert_eq!(d.attachments[0].name, "Plan.pdf");
    // Gleiche Kennung: Passwörter im Schlüsselbund passen wieder.
    assert_eq!(
        neu.run(|c| account::list(c)).unwrap()[0].id,
        "0123456789abcdef0123456789abcdef"
    );
    assert_eq!(neu.run(|c| dstore::list_accounts(c)).unwrap().len(), 1);
}
