//! Makros: speichern und prüfen, markieren, antworten/weiterleiten,
//! verschieben. Missbrauchsfälle: fremde Nachricht, Kopfzeilen-Injektion,
//! Antwort an sich selbst, geschütztes Zitat ohne Schlüssel.
//! Nur synthetische Konten und Nachrichten.

use std::sync::Arc;

use mailkern::account::{self, NewAccount, Security, Server};
use mailkern::macros::{self, Macro, Original, Step};
use mailkern::openpgp::pgpmime;
use mailkern::send::{self, Mark, Status};
use mailkern::store::{self, Db, VaultDb};
use mailkern::tls::Trust;
use mailkern::{Error, aliases, drafts, imap, sync};
use testserver::imap::{self as fake_imap, ImapServer, Shared};
use testserver::smtp::{self as fake_smtp, SmtpServer};
use testserver::{HOST, TestCa, random_secret};
use tresor::{KdfParams, Vault};

const USER: &str = "alice@example.org";

struct Env {
    _tmp: tempfile::TempDir,
    vault: Arc<Vault>,
    ca: TestCa,
    password: String,
    store: Shared,
    _imap: ImapServer,
    _smtp: SmtpServer,
    acc: account::Account,
}

fn mail(from: &str, subject: &str) -> Vec<u8> {
    format!("From: {from}\r\nTo: info@example.org\r\nSubject: {subject}\r\nMessage-ID: <{subject}@example.org>\r\n\r\nInhalt {subject}\r\n").into_bytes()
}

async fn env(smtp: fake_smtp::Misbehavior) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let vault = Arc::new(
        Vault::create(
            &tmp.path().join("t"),
            &random_secret(),
            KdfParams::RECOMMENDED,
        )
        .unwrap(),
    );
    let ca = TestCa::new("Test-CA Makros");
    let password = random_secret();
    let store: Shared = Default::default();
    {
        let mut st = store.lock().unwrap();
        st.create("Ablage", &[]);
        st.add("INBOX", &mail("Bob <bob@example.org>", "eins"), &[]);
        st.add("INBOX", &mail("carol@example.org", "zwei"), &[]);
        st.add("INBOX", &mail(USER, "selbst"), &[]);
    }
    let imap = ImapServer::start(fake_imap::Config {
        mode: fake_imap::Mode::ImplicitTls,
        tls: ca.server_config(&[HOST]),
        user: USER.into(),
        password: password.clone(),
        misbehavior: fake_imap::Misbehavior::None,
        store: store.clone(),
    })
    .await;
    let smtp = SmtpServer::start(fake_smtp::Config {
        mode: fake_smtp::Mode::ImplicitTls,
        tls: ca.server_config(&[HOST]),
        user: USER.into(),
        password: password.clone(),
        misbehavior: smtp,
    })
    .await;
    let srv = |port| Server {
        host: HOST.into(),
        port,
        security: Security::Tls,
    };
    let db = VaultDb::new(vault.clone()).unwrap();
    let acc = db
        .run(|c| {
            account::create(
                c,
                NewAccount {
                    name: "Alice".into(),
                    email: USER.into(),
                    username: USER.into(),
                    imap: srv(imap.port()),
                    smtp: srv(smtp.port()),
                },
            )
        })
        .unwrap();
    let e = Env {
        _tmp: tmp,
        vault,
        ca,
        password,
        store,
        _imap: imap,
        _smtp: smtp,
        acc,
    };
    let mut s = e.session().await;
    sync::sync_account(&mut s, &e.acc.id, &e.db())
        .await
        .unwrap();
    e
}

impl Env {
    fn db(&self) -> VaultDb {
        VaultDb::new(self.vault.clone()).unwrap()
    }
    fn trust(&self) -> Trust {
        Trust::Roots(vec![self.ca.root()])
    }
    async fn session(&self) -> imap::ImapSession {
        imap::connect(&self.acc.imap, USER, &self.password, &self.trust())
            .await
            .unwrap()
    }
    fn folder(&self, name: &str) -> i64 {
        self.db()
            .run(|c| store::local_folders(c, &self.acc.id))
            .unwrap()
            .into_iter()
            .find(|f| f.name == name)
            .unwrap()
            .id
    }
    fn id(&self, subject: &str) -> i64 {
        let inbox = self.folder("INBOX");
        self.db()
            .run(|c| store::list_messages(c, &self.acc.id, inbox, 0, 50))
            .unwrap()
            .into_iter()
            .find(|m| m.subject == subject)
            .unwrap()
            .id
    }
    fn save(&self, steps: Vec<Step>) -> mailkern::Result<Macro> {
        self.db().run(|c| {
            macros::save(
                c,
                Macro {
                    id: String::new(),
                    name: " Erledigt ".into(),
                    steps: steps.clone(),
                },
            )
        })
    }
    fn original(&self, mid: i64) -> Original {
        let raw = self
            .db()
            .run(|c| store::message_raw(c, &self.acc.id, mid))
            .unwrap()
            .unwrap();
        original(mid, &raw)
    }
    fn compose(&self, m: &Macro, o: &Original) -> mailkern::Result<Vec<macros::Sending>> {
        self.db().run(|c| macros::compose(c, m, &self.acc.id, o))
    }
    fn server(&self, folder: &str) -> Vec<(String, Vec<String>)> {
        let mut st = self.store.lock().unwrap();
        st.mailbox(folder)
            .messages
            .iter()
            .map(|m| {
                let raw = String::from_utf8_lossy(&m.raw).into_owned();
                let s = raw.lines().find_map(|l| l.strip_prefix("Subject: "));
                (s.unwrap_or_default().to_owned(), m.flags.clone())
            })
            .collect()
    }
}

fn original(mid: i64, raw: &[u8]) -> Original {
    Original {
        reply: mailkern::mime::reply_info(raw).unwrap(),
        reply_meta: drafts::reply_meta(mid, raw).unwrap(),
        forward: Some((
            pgpmime::forward_info(raw, &[], &[]).unwrap_or_default(),
            drafts::forward_meta(mid, raw),
            Vec::new(),
        )),
    }
}

fn reply(text: &str) -> Step {
    Step::Reply { text: text.into() }
}
fn forward(to: &str) -> Step {
    Step::Forward {
        to: vec![to.into()],
        text: "Zur Kenntnis".into(),
    }
}
fn label() -> Step {
    Step::Label {
        keyword: "Erledigt".into(),
    }
}

#[tokio::test]
async fn speichern_pruefen_sortieren() {
    let e = env(fake_smtp::Misbehavior::None).await;
    let target = Step::Move {
        folder_id: e.folder("Ablage"),
    };
    let a = e.save(vec![reply("Danke"), target.clone()]).unwrap();
    assert_eq!(a.name, "Erledigt");
    let b = e.save(vec![Step::Flag]).unwrap();
    let ids = |v: Vec<Macro>| v.into_iter().map(|m| m.id).collect::<Vec<_>>();
    e.db().run(|c| macros::reorder(c, &b.id, true)).unwrap();
    assert_eq!(
        ids(e.db().run(|c| macros::list(c)).unwrap()),
        [b.id.clone(), a.id.clone()]
    );
    e.db().run(|c| macros::delete(c, &b.id)).unwrap();
    assert_eq!(ids(e.db().run(|c| macros::list(c)).unwrap()), [a.id]);

    for bad in [
        vec![],
        vec![reply("  ")],
        vec![reply("a\u{0}b")],
        vec![reply("a"), reply("b")],
        vec![forward("keine-adresse")],
        vec![forward("bob@example.org\r\nBcc: boese@example.org")],
        vec![Step::Move { folder_id: 9999 }],
        vec![target, Step::Spam],
        vec![Step::MarkRead, Step::MarkUnread],
        vec![Step::Label {
            keyword: "$Junk".into(),
        }],
    ] {
        assert!(e.save(bad.clone()).is_err(), "{bad:?}");
    }
    assert!(
        serde_json::from_str::<Macro>(r#"{"name":"x","steps":[{"kind":"delete"}]}"#).is_err(),
        "unbekannter Schritt"
    );
}

#[tokio::test]
async fn unlesbare_liste_wird_nicht_ueberschrieben() {
    let e = env(fake_smtp::Misbehavior::None).await;
    e.db()
        .run(|c| store::set_setting(c, "macros", "[{\"neu\":1}]"))
        .unwrap();
    assert!(e.save(vec![Step::Flag]).is_err());
    let v = e.db().run(|c| store::get_setting(c, "macros")).unwrap();
    assert_eq!(v.as_deref(), Some("[{\"neu\":1}]"));
}

#[tokio::test]
async fn vorpruefung_vor_jeder_aenderung() {
    let e = env(fake_smtp::Misbehavior::None).await;
    let (inbox, ablage, eins) = (e.folder("INBOX"), e.folder("Ablage"), e.id("eins"));
    let prepare = |m: &Macro, folder: i64, ids: &[i64]| {
        e.db()
            .run(|c| macros::prepare(c, m, &e.acc.id, folder, ids))
    };
    let spam = e.save(vec![reply("Nein"), Step::Spam]).unwrap();
    assert!(
        prepare(&spam, inbox, &[eins]).is_err(),
        "Konto ohne Spam-Ordner: nicht erst senden"
    );
    let m = e.save(vec![Step::Move { folder_id: ablage }]).unwrap();
    assert!(
        prepare(&m, ablage, &[eins]).is_err(),
        "Nachricht liegt nicht in diesem Ordner"
    );
    assert_eq!(
        prepare(&m, inbox, &[eins]).unwrap().unwrap().folder_id,
        ablage
    );
    let here = e.save(vec![Step::Move { folder_id: inbox }]).unwrap();
    assert_eq!(prepare(&here, inbox, &[eins]).unwrap(), None);
    let many: Vec<i64> = vec![eins; macros::MAX_BATCH_SENDING + 1];
    let r = e.save(vec![reply("Danke")]).unwrap();
    assert!(prepare(&r, inbox, &many).is_err());
}

#[tokio::test]
async fn ganzer_ablauf_antwort_label_verschieben() {
    let e = env(fake_smtp::Misbehavior::None).await;
    let (inbox, ablage) = (e.folder("INBOX"), e.folder("Ablage"));
    let ids = [e.id("eins"), e.id("zwei")];
    let m = e
        .save(vec![
            Step::MarkRead,
            Step::Flag,
            label(),
            reply("Danke, ist erledigt."),
            forward("Buchhaltung <buch@example.com>"),
            Step::Move { folder_id: ablage },
        ])
        .unwrap();
    let db = e.db();
    let mut s = e.session().await;
    macros::mark(&db, &mut s, &e.acc.id, inbox, &ids, &m)
        .await
        .unwrap();
    for mid in ids {
        let out = e.compose(&m, &e.original(mid)).unwrap();
        assert_eq!(
            out.iter().map(|s| s.mark).collect::<Vec<_>>(),
            [Mark::Answered, Mark::Forwarded]
        );
        let queued = db
            .run(|c| macros::enqueue(c, &e.acc.id, mid, &out))
            .unwrap();
        for id in queued {
            let st = send::deliver(&db, &e.acc, &e.password, &e.trust(), id)
                .await
                .unwrap();
            assert_eq!(st, Status::Accepted);
        }
    }
    macros::move_within(&db, &mut s, &e.acc.id, inbox, &ids, ablage)
        .await
        .unwrap();
    assert_eq!(e.server("INBOX").len(), 1, "nur die dritte bleibt");
    let moved = e.server("Ablage");
    assert_eq!(moved.len(), 2);
    for (subject, flags) in moved {
        for f in [
            "\\Seen",
            "\\Flagged",
            "Erledigt",
            "\\Answered",
            "$Forwarded",
        ] {
            assert!(flags.iter().any(|x| x == f), "{subject}: {f} in {flags:?}");
        }
    }
}

#[tokio::test]
async fn inhalt_von_antwort_und_weiterleitung() {
    let e = env(fake_smtp::Misbehavior::None).await;
    e.db()
        .run(|c| {
            account::set_signature(c, &e.acc.id, "Alice Beispiel")?;
            aliases::save(c, &e.acc.id, None, "info@example.org", None).map(|_| ())
        })
        .unwrap();
    let m = e
        .save(vec![reply("Danke."), forward("buch@example.com")])
        .unwrap();
    let out = e.compose(&m, &e.original(e.id("eins"))).unwrap();
    let a = &out[0].items[0];
    assert_eq!(a.env_to, ["bob@example.org"]);
    assert_eq!(
        a.env_from, "info@example.org",
        "Alias, der angeschrieben war"
    );
    let raw = String::from_utf8_lossy(&a.raw);
    assert!(raw.contains("Subject: Re: eins"));
    assert!(raw.contains("In-Reply-To: <eins@example.org>"));
    let (text, sig, quote) = (
        raw.find("Danke.").unwrap(),
        raw.find("Alice Beispiel").unwrap(),
        raw.find("> Inhalt eins").unwrap(),
    );
    assert!(text < sig && sig < quote);
    let w = &out[1].items[0];
    assert_eq!(w.env_to, ["buch@example.com"]);
    assert!(String::from_utf8_lossy(&w.raw).contains("Inhalt eins"));
}

#[tokio::test]
async fn keine_antwort_an_sich_selbst() {
    let e = env(fake_smtp::Misbehavior::None).await;
    let m = e.save(vec![reply("Danke")]).unwrap();
    assert!(e.compose(&m, &e.original(e.id("selbst"))).is_err());
}

/// Geschütztes Zitat nie unverschlüsselt: Ohne Schlüssel des Empfängers
/// entsteht gar keine Nachricht, auch nicht die andere des Makros.
#[tokio::test]
async fn verschluesseltes_original_nie_im_klartext() {
    let e = env(fake_smtp::Misbehavior::None).await;
    let raw = b"From: bob@example.org\r\nTo: alice@example.org\r\nSubject: ...\r\nMessage-ID: <g@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--b\r\nContent-Type: application/octet-stream\r\n\r\n-----BEGIN PGP MESSAGE-----\r\n\r\nAAAA\r\n-----END PGP MESSAGE-----\r\n\r\n--b--\r\n";
    for steps in [vec![reply("Danke")], vec![forward("buch@example.com")]] {
        let m = e.save(steps).unwrap();
        let r = e.compose(&m, &original(1, raw));
        assert!(matches!(r, Err(Error::ProtectedReply)));
    }
}
