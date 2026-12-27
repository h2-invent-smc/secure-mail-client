//! Verschieben in einen Ordner eines anderen Kontos (#203): Ablegen im Ziel,
//! erst danach Entfernen des Originals. Kein Abbruch darf eine Nachricht
//! verlieren. Nur synthetische Daten.

use std::sync::Arc;
use std::time::Duration;

use mailkern::account::{self, NewAccount, Security, Server};
use mailkern::imap::{self, ImapSession};
use mailkern::store::{self, Db, VaultDb};
use mailkern::tls::Trust;
use mailkern::transfer::{self, Report};
use mailkern::{Error, sync};
use testserver::imap::{Config, ImapServer, Misbehavior, Mode, Shared};
use testserver::{HOST, TestCa, random_secret};
use tresor::{KdfParams, Vault};

fn mail(nr: u32) -> Vec<u8> {
    // 8-Bit-Zeichen, Punktzeile und fehlendes Zeilenende: muss Byte für Byte
    // ankommen.
    format!(
        "From: absender{nr}@example.org\r\nTo: alice@example.org\r\nSubject: Nachricht {nr}\r\nDate: Wed, 02 Dec 2026 10:00:00 +0000\r\nMessage-ID: <{nr}@example.org>\r\n\r\nGrüße {nr}\r\n.\r\n{{5}}\r\nEnde"
    )
    .into_bytes()
}

struct Side {
    id: String,
    user: String,
    password: String,
    store: Shared,
    server: ImapServer,
}

struct Env {
    _tmp: tempfile::TempDir,
    vault: Arc<Vault>,
    vault_password: String,
    ca: TestCa,
    a: Side,
    b: Side,
}

async fn side(ca: &TestCa, db: &VaultDb, name: &str, store: Shared) -> Side {
    let user = format!("{name}@example.org");
    let password = random_secret();
    let server = ImapServer::start(Config {
        mode: Mode::ImplicitTls,
        tls: ca.server_config(&[HOST]),
        user: user.clone(),
        password: password.clone(),
        misbehavior: Misbehavior::None,
        store: store.clone(),
    })
    .await;
    let s = |h: &str| Server {
        host: h.into(),
        port: 993,
        security: Security::Tls,
    };
    let id = db
        .run(|c| {
            account::create(
                c,
                NewAccount {
                    name: name.into(),
                    email: user.clone(),
                    username: user.clone(),
                    imap: s("imap.example.org"),
                    smtp: s("smtp.example.org"),
                },
            )
        })
        .unwrap()
        .id;
    Side {
        id,
        user,
        password,
        store,
        server,
    }
}

/// Zwei Konten; mit `shared` zeigen beide auf dasselbe Postfach.
async fn env_with(shared: bool) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let vault_password = random_secret();
    let vault = Arc::new(
        Vault::create(
            &tmp.path().join("t"),
            &vault_password,
            KdfParams::RECOMMENDED,
        )
        .unwrap(),
    );
    let ca = TestCa::new("Test-CA Konten verschieben");
    let db = VaultDb::new(vault.clone()).unwrap();
    let quelle: Shared = Default::default();
    {
        let mut st = quelle.lock().unwrap();
        st.create("Papierkorb", &["\\Trash"]);
        for nr in 1..=3 {
            st.add("INBOX", &mail(nr), &["\\Seen", "\\Flagged", "projekt"]);
        }
    }
    let ziel: Shared = if shared {
        quelle.clone()
    } else {
        Default::default()
    };
    ziel.lock().unwrap().create("Kunden", &[]);
    let a = side(&ca, &db, "alice", quelle).await;
    let b = side(&ca, &db, "firma", ziel).await;
    let e = Env {
        _tmp: tmp,
        vault,
        vault_password,
        ca,
        a,
        b,
    };
    e.sync(&e.a).await;
    e.sync(&e.b).await;
    e
}

async fn env() -> Env {
    env_with(false).await
}

impl Env {
    fn db(&self) -> VaultDb {
        VaultDb::new(self.vault.clone()).unwrap()
    }

    async fn session(&self, s: &Side) -> ImapSession {
        imap::connect(
            &Server {
                host: HOST.into(),
                port: s.server.port(),
                security: Security::Tls,
            },
            &s.user,
            &s.password,
            &Trust::Roots(vec![self.ca.root()]),
        )
        .await
        .unwrap()
    }

    async fn sync(&self, s: &Side) {
        let mut x = self.session(s).await;
        sync::sync_account(&mut x, &s.id, &self.db()).await.unwrap();
    }

    fn folder(&self, s: &Side, name: &str) -> i64 {
        self.db()
            .run(|c| store::local_folders(c, &s.id))
            .unwrap()
            .into_iter()
            .find(|f| f.name == name)
            .unwrap()
            .id
    }

    fn local(&self, s: &Side, folder: &str) -> Vec<(i64, String)> {
        let f = self.folder(s, folder);
        let mut v: Vec<_> = self
            .db()
            .run(|c| store::list_messages(c, &s.id, f, 0, 100))
            .unwrap()
            .into_iter()
            .map(|m| (m.id, m.subject))
            .collect();
        v.sort();
        v
    }

    fn message(&self, nr: u32) -> i64 {
        let subject = format!("Nachricht {nr}");
        self.local(&self.a, "INBOX")
            .into_iter()
            .find(|(_, s)| *s == subject)
            .unwrap()
            .0
    }

    fn plan(&self, ids: &[i64]) -> mailkern::Result<transfer::Transfer> {
        let (from, to) = (
            self.folder(&self.a, "INBOX"),
            self.folder(&self.b, "Kunden"),
        );
        self.db()
            .run(|c| transfer::plan(c, &self.a.id, from, ids, &self.b.id, to))
    }

    async fn run(&self, ids: &[i64]) -> mailkern::Result<Report> {
        let plan = self.plan(ids)?;
        let mut from = self.session(&self.a).await;
        let mut to = self.session(&self.b).await;
        transfer::execute(&self.db(), &mut from, &mut to, &plan).await
    }

    /// Nachrichten 1..=3 sind auf mindestens einem der Server vorhanden.
    fn nothing_lost(&self) {
        let mut all = raws(&self.a, "INBOX");
        all.extend(raws(&self.b, "Kunden"));
        for nr in 1..=3 {
            assert!(all.contains(&mail(nr)), "Nachricht {nr} fehlt");
        }
    }
}

fn raws(s: &Side, folder: &str) -> Vec<Vec<u8>> {
    let mut st = s.store.lock().unwrap();
    st.mailbox(folder)
        .messages
        .iter()
        .map(|m| m.raw.clone())
        .collect()
}

#[tokio::test]
async fn verschiebt_unveraendert_mit_markierungen_und_datum() {
    let e = env().await;
    let ids = [e.message(1), e.message(3)];
    let r = e.run(&ids).await.unwrap();
    assert_eq!(r.moved, ids);
    assert_eq!(r.error, None);

    assert_eq!(raws(&e.a, "INBOX"), [mail(2)]);
    assert_eq!(raws(&e.b, "Kunden"), [mail(1), mail(3)]);
    {
        let mut st = e.b.store.lock().unwrap();
        let mut flags = st.mailbox("Kunden").messages[0].flags.clone();
        flags.sort();
        assert_eq!(flags, ["\\Flagged", "\\Seen", "projekt"]);
        assert_eq!(
            st.append_dates[0].as_deref(),
            Some("02-Dec-2026 10:00:00 +0000")
        );
    }
    // Nie ein einfaches EXPUNGE oder ein CLOSE, das entfernt.
    assert_eq!(e.a.store.lock().unwrap().plain_expunges, 0);
    assert_eq!(e.b.store.lock().unwrap().plain_expunges, 0);
    // Lokal sofort richtig, ohne weiteren Abgleich.
    assert_eq!(e.local(&e.a, "INBOX").len(), 1);
    assert_eq!(e.local(&e.b, "Kunden").len(), 2);
    // Der nächste Abgleich ändert daran nichts.
    e.sync(&e.a).await;
    e.sync(&e.b).await;
    assert_eq!(e.local(&e.a, "INBOX").len(), 1);
    assert_eq!(e.local(&e.b, "Kunden").len(), 2);
}

#[tokio::test]
async fn ziel_lehnt_ab_original_bleibt() {
    let e = env().await;
    e.b.store.lock().unwrap().append_fails = true;
    let r = e.run(&[e.message(1), e.message(2)]).await.unwrap();
    assert!(r.moved.is_empty());
    assert_eq!(r.error, Some(Error::TransferRefused.to_string()));
    assert_eq!(raws(&e.a, "INBOX").len(), 3);
    assert_eq!(e.local(&e.a, "INBOX").len(), 3);
    // Beim ersten Fehler Schluss: keine weiteren Versuche.
    assert_eq!(e.b.store.lock().unwrap().append_dates.len(), 1);
}

#[tokio::test]
async fn abbruch_beim_ablegen_original_bleibt() {
    let e = env().await;
    e.b.store.lock().unwrap().append_drops = true;
    let r = e.run(&[e.message(1), e.message(2)]).await.unwrap();
    assert!(r.moved.is_empty());
    assert_eq!(r.error, Some(Error::TransferUnclear.to_string()));
    // Ohne OK des Ziels wird nie entfernt, auch wenn die Kopie ankam.
    assert_eq!(raws(&e.a, "INBOX").len(), 3);
    assert_eq!(raws(&e.b, "Kunden").len(), 1);
    assert_eq!(e.local(&e.a, "INBOX").len(), 3);
}

#[tokio::test]
async fn entfernen_scheitert_wird_gemeldet() {
    for fail in ["expunge", "store"] {
        let e = env().await;
        {
            let mut st = e.a.store.lock().unwrap();
            st.remove_fails = fail == "expunge";
            st.store_fails = fail == "store";
        }
        let r = e.run(&[e.message(1), e.message(2)]).await.unwrap();
        assert!(r.moved.is_empty(), "{fail}");
        assert_eq!(r.error, Some(Error::TransferOriginalKept.to_string()));
        // Lokal steht das Original weiter da; nichts Weiteres übertragen.
        assert_eq!(raws(&e.a, "INBOX").len(), 3);
        assert_eq!(e.local(&e.a, "INBOX").len(), 3);
        assert_eq!(raws(&e.b, "Kunden").len(), 1);
    }
}

#[tokio::test]
async fn ohne_sicheres_entfernen_wird_nichts_uebertragen() {
    let e = env().await;
    {
        let mut st = e.a.store.lock().unwrap();
        st.no_move = true;
        st.no_uidplus = true;
    }
    let r = e.run(&[e.message(1)]).await;
    assert!(matches!(r, Err(Error::DeleteUnsupported)));
    assert!(raws(&e.b, "Kunden").is_empty());
    // Nur MOVE: Das Original geht in den Papierkorb des Quellkontos.
    e.a.store.lock().unwrap().no_move = false;
    let r = e.run(&[e.message(1)]).await.unwrap();
    assert_eq!(r.moved.len(), 1);
    assert_eq!(raws(&e.a, "Papierkorb"), [mail(1)]);
    assert_eq!(raws(&e.b, "Kunden"), [mail(1)]);
}

#[tokio::test]
async fn neue_uidvalidity_in_der_quelle_stoppt() {
    let e = env().await;
    let id = e.message(1);
    e.a.store.lock().unwrap().renumber("INBOX");
    let r = e.run(&[id]).await;
    assert!(matches!(r, Err(Error::UidValidityChanged)));
    assert_eq!(raws(&e.a, "INBOX").len(), 3);
    assert!(raws(&e.b, "Kunden").is_empty());
}

#[tokio::test]
async fn kontotrennung_wird_im_kern_geprueft() {
    let e = env().await;
    let (inbox, kunden) = (e.folder(&e.a, "INBOX"), e.folder(&e.b, "Kunden"));
    let id = e.message(1);
    let plan = |from: &str, folder: i64, ids: &[i64], to: &str, target: i64| {
        e.db()
            .run(|c| transfer::plan(c, from, folder, ids, to, target))
            .map(|_| ())
    };
    let (a, b) = (e.a.id.as_str(), e.b.id.as_str());
    assert!(plan(a, inbox, &[id], b, kunden).is_ok());
    // Zielordner gehört nicht zum genannten Zielkonto.
    assert!(matches!(
        plan(a, inbox, &[id], b, inbox),
        Err(Error::NotFound)
    ));
    // Nachricht bzw. Ordner gehören nicht zum genannten Quellkonto.
    assert!(matches!(
        plan(b, kunden, &[id], a, inbox),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        plan(b, inbox, &[id], a, inbox),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        plan(a, inbox, &[id], a, inbox),
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        plan(a, inbox, &[], b, kunden),
        Err(Error::InvalidInput(_))
    ));
}

/// Beide Konten zeigen auf dasselbe Postfach: Die Nachricht darf nicht als
/// „schon vorhanden“ gelten und dann gelöscht werden.
#[tokio::test]
async fn dasselbe_postfach_in_zwei_konten_verliert_nichts() {
    let e = env_with(true).await;
    let (from, to) = (e.folder(&e.a, "INBOX"), e.folder(&e.b, "INBOX"));
    let id = e.message(1);
    let plan = e
        .db()
        .run(|c| transfer::plan(c, &e.a.id, from, &[id], &e.b.id, to))
        .unwrap();
    let mut x = e.session(&e.a).await;
    let mut y = e.session(&e.b).await;
    let r = transfer::execute(&e.db(), &mut x, &mut y, &plan)
        .await
        .unwrap();
    assert_eq!(r.moved, [id]);
    let mut all = raws(&e.a, "INBOX");
    all.sort();
    assert_eq!(all, [mail(1), mail(2), mail(3)]);
}

#[tokio::test]
async fn sperre_waehrenddessen_verliert_nichts() {
    let e = env().await;
    let ids = [e.message(1), e.message(2), e.message(3)];
    let plan = e.plan(&ids).unwrap();
    e.a.store.lock().unwrap().fetch_delay = Duration::from_millis(150);
    let mut from = e.session(&e.a).await;
    let mut to = e.session(&e.b).await;
    let db = e.db();
    let vault = e.vault.clone();
    let (r, ()) = tokio::join!(transfer::execute(&db, &mut from, &mut to, &plan), async {
        // Während die zweite Nachricht geladen wird.
        tokio::time::sleep(Duration::from_millis(450)).await;
        vault.lock();
    });
    let r = r.unwrap();
    assert!(r.error.is_some());
    assert!(r.moved.len() < 3);
    e.nothing_lost();
    let writes = e.b.store.lock().unwrap().append_dates.len();
    assert!(writes < 3);
    // Nach dem Entsperren und Abgleich ist alles wieder sichtbar.
    e.vault.unlock(&e.vault_password).unwrap();
    e.a.store.lock().unwrap().fetch_delay = Duration::ZERO;
    e.sync(&e.a).await;
    e.sync(&e.b).await;
    assert!(e.local(&e.a, "INBOX").len() + e.local(&e.b, "Kunden").len() >= 3);
}

/// Das Zielkonto lädt nur neuere Nachrichten: Die verschobene bleibt sichtbar.
#[tokio::test]
async fn aeltere_nachricht_bleibt_im_zielkonto_sichtbar() {
    let e = env().await;
    e.b.store.lock().unwrap().honor_since = true;
    let stichtag = 1_798_000_000; // nach dem 2. Dezember 2026
    e.db()
        .run(|c| account::set_sync_since(c, &e.b.id, Some(stichtag)))
        .unwrap();
    e.run(&[e.message(2)]).await.unwrap();
    assert_eq!(e.local(&e.b, "Kunden").len(), 1);
    e.sync(&e.b).await;
    assert_eq!(e.local(&e.b, "Kunden").len(), 1);
}

#[tokio::test]
async fn fehlende_und_zu_grosse_nachricht_werden_uebersprungen() {
    let e = env().await;
    let mut gross = mail(9);
    gross.resize(mailkern::mime::MAX_MESSAGE + 1, b'x');
    e.a.store.lock().unwrap().add("INBOX", &gross, &[]);
    e.sync(&e.a).await;
    let ids = [e.message(9), e.message(1), e.message(2)];
    // Nachricht 1 hat inzwischen ein anderes Programm entfernt.
    e.a.store
        .lock()
        .unwrap()
        .mailbox("INBOX")
        .messages
        .retain(|m| m.raw != mail(1));
    let r = e.run(&ids).await.unwrap();
    assert_eq!(r.moved, [ids[2]]);
    assert_eq!(r.error, Some(Error::MessageTooLarge.to_string()));
    assert_eq!(raws(&e.b, "Kunden"), [mail(2)]);
    assert!(raws(&e.a, "INBOX").contains(&gross));
}

#[tokio::test]
async fn ziel_ohne_schluesselwoerter() {
    let e = env().await;
    e.b.store.lock().unwrap().no_keywords = true;
    let r = e.run(&[e.message(1)]).await.unwrap();
    assert_eq!(r.moved.len(), 1);
    let mut st = e.b.store.lock().unwrap();
    let mut flags = st.mailbox("Kunden").messages[0].flags.clone();
    flags.sort();
    assert_eq!(flags, ["\\Flagged", "\\Seen"]);
}
