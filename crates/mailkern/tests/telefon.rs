//! Telefonnummern aus den Kontakten: Auswahl zum Wählen und Name zu einer
//! Rufnummer. Nur synthetische Daten.

use std::sync::Arc;

use mailkern::dav::store;
use mailkern::sip;
use mailkern::store::{Db, VaultDb};
use tresor::{KdfParams, Vault};

fn card(uid: &str, name: &str, tel: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\n{tel}END:VCARD\r\n")
}

#[test]
fn nummern_aus_den_kontakten() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = Arc::new(
        Vault::create(
            &tmp.path().join("t"),
            &testserver::random_secret(),
            KdfParams::RECOMMENDED,
        )
        .unwrap(),
    );
    let db = VaultDb::new(vault).unwrap();
    db.run(|c| store::set_local(c, true)).unwrap();
    let book = db
        .run(|c| store::list_collections(c))
        .unwrap()
        .into_iter()
        .find(|c| c.kind == "addressbook")
        .unwrap();
    let coll = db.run(|c| store::collection(c, book.id)).unwrap();
    let add = |uid: &str, name: &str, tel: &str| {
        let raw = card(uid, name, tel);
        db.run(|c| store::local_store_new(c, &coll, uid, &raw))
            .unwrap()
    };
    let erika = add(
        "a",
        "Erika Beispiel",
        "TEL;TYPE=CELL:030 / 123 456\r\nTEL:kein-anschluss@evil.test\r\n",
    );
    add("b", "Ohne Nummer", "");
    add("c", "Nur Unwählbares", "TEL:abc\r\n");

    let list = db.run(|c| sip::contacts(c)).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].id, list[0].name.as_str()),
        (erika, "Erika Beispiel")
    );
    assert_eq!(list[0].phones.len(), 1, "nur wählbare Nummern");

    let ask = ["+4930123456", "", "+4930123457", "123456"].map(String::from);
    let names = || db.run(|c| sip::names(c, &ask)).unwrap();
    assert_eq!(
        names(),
        [Some("Erika Beispiel".to_owned()), None, None, None]
    );

    // Vorgemerkt gelöscht: weder wählbar noch als Name sichtbar.
    db.run(|c| {
        c.execute(
            "UPDATE dav_items SET pending = 'delete' WHERE id = ?1",
            [erika],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(db.run(|c| sip::contacts(c)).unwrap().is_empty());
    assert_eq!(names(), [None, None, None, None]);
}
