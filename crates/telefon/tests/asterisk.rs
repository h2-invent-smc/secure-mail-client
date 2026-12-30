//! Zwei Telefone über eine echte Asterisk-Anlage (Testreihe zu
//! `docs/telefon.md`, „Ende-zu-Ende verschlüsseln“): UDP sowie TLS mit SRTP,
//! je mit und ohne `direct_media`, umgewandelter Codec und gesperrt
//! angenommener Anruf.
//!
//! Braucht `asterisk` mit PJSIP und SRTP (Debian/Ubuntu: Paket `asterisk`):
//! `cargo test -p telefon --test asterisk -- --ignored`. Alles läuft auf
//! 127.0.0.1 mit erzeugten Zugängen und Zertifikaten.

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use telefon::audio::{Audio, CallAudio, Tone};
use telefon::e2e::{E2e, Peer, Rule};
use telefon::identity::Identity;
use telefon::media::Queue;
use telefon::{
    Account, CallInfo, CallRecord, Observer, Phase, Phone, Registration, Snapshot, Transport,
};
use testserver::TestCa;
use zeroize::Zeroizing;

/// Länger als eine unbeantwortete Anfrage (30 s).
const WAIT: Duration = Duration::from_secs(45);
const UDP: u16 = 15060;
const TLS: u16 = 15061;
const SECRET: &str = "synthetisch";

/// Beendet nur die selbst gestartete Anlage.
struct Asterisk(Child);

impl Drop for Asterisk {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Zugänge je Fall: `<fall>a` ruft `<fall>b`.
struct Case {
    name: &'static str,
    tls: bool,
    direct: bool,
    /// Beide Seiten bekommen verschiedene Codecs.
    convert: bool,
}

const CASES: [Case; 11] = [
    case("udp", false, false, false),
    case("udpd", false, true, false),
    case("tls", true, false, false),
    case("tlsd", true, true, false),
    case("conv", true, false, true),
    case("lock", true, false, false),
    case("lockd", true, true, false),
    case("open", true, false, false),
    case("keyu", false, false, false),
    case("keyd", true, true, false),
    case("keyx", true, false, false),
];

const fn case(name: &'static str, tls: bool, direct: bool, convert: bool) -> Case {
    Case {
        name,
        tls,
        direct,
        convert,
    }
}

fn start(ca: &TestCa) -> Asterisk {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("asterisk");
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["db", "keys", "spool", "run", "log"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let d = dir.display();
    let modules = [
        "/usr/lib/x86_64-linux-gnu/asterisk/modules",
        "/usr/lib/aarch64-linux-gnu/asterisk/modules",
        "/usr/lib/asterisk/modules",
    ]
    .into_iter()
    .find(|p| Path::new(p).join("chan_pjsip.so").exists())
    .expect("Asterisk mit PJSIP fehlt");
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "asterisk.conf",
        &format!(
            "[directories]\nastetcdir => {d}\nastmoddir => {modules}\n\
             astvarlibdir => /var/lib/asterisk\nastdatadir => /usr/share/asterisk\n\
             astagidir => /usr/share/asterisk/agi-bin\nastdbdir => {d}/db\n\
             astkeydir => {d}/keys\nastspooldir => {d}/spool\n\
             astrundir => {d}/run\nastlogdir => {d}/log\n"
        ),
    );
    write("modules.conf", "[modules]\nautoload=yes\n");
    write("logger.conf", "[general]\n[logfiles]\n");
    write(
        "rtp.conf",
        "[general]\nrtpstart=20000\nrtpend=20200\nstrictrtp=yes\n",
    );
    let (cert, key) = ca.server_pem(&["localhost"]);
    write("cert.pem", &cert);
    write("key.pem", &key);
    let mut sip = format!(
        "[udp]\ntype=transport\nprotocol=udp\nbind=127.0.0.1:{UDP}\n\
         [tls]\ntype=transport\nprotocol=tls\nbind=127.0.0.1:{TLS}\n\
         cert_file={d}/cert.pem\npriv_key_file={d}/key.pem\nmethod=tlsv1_2\n"
    );
    let mut ext = String::from("[t]\n");
    for (n, c) in CASES.iter().enumerate() {
        for side in ["a", "b"] {
            let codec = if c.convert && side == "b" {
                "ulaw"
            } else {
                "alaw"
            };
            let (yes, srtp) = (
                if c.direct { "yes" } else { "no" },
                if c.tls { "sdes" } else { "no" },
            );
            let u = format!("{}{side}", c.name);
            write!(
                sip,
                "[{u}]\ntype=endpoint\ncontext=t\ndisallow=all\nallow={codec}\naors={u}\n\
                 auth={u}\ndirect_media={yes}\nmedia_encryption={srtp}\n\
                 [{u}]\ntype=aor\nmax_contacts=1\nremove_existing=yes\n\
                 [{u}]\ntype=auth\nauth_type=userpass\nusername={u}\npassword={SECRET}\n"
            )
            .unwrap();
        }
        writeln!(ext, "exten => {n},1,Dial(PJSIP/{}b)", c.name).unwrap();
    }
    write("pjsip.conf", &sip);
    write("extensions.conf", &ext);
    let child = Command::new("asterisk")
        .args(["-f", "-C"])
        .arg(dir.join("asterisk.conf"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("Asterisk lässt sich nicht starten");
    Asterisk(child)
}

#[derive(Default)]
struct Sound(Mutex<Option<CallAudio>>);

impl Audio for Sound {
    fn open(&self) -> Result<CallAudio, String> {
        let a = CallAudio {
            mic: Queue::new(80_000),
            speaker: Queue::new(1_600),
        };
        *self.0.lock().unwrap() = Some(a.clone());
        Ok(a)
    }
    fn close(&self) {}
    fn tone(&self, _: Option<Tone>) {}
}

struct Quiet;

impl Observer for Quiet {
    fn changed(&self, _: &Snapshot) {}
    fn ended(&self, _: &CallRecord) {}
}

struct Side {
    phone: Phone,
    sound: Arc<Sound>,
}

impl Side {
    async fn new(case: &Case, side: &str, tls: &Transport) -> Side {
        let account = Account {
            server: "localhost".into(),
            port: if case.tls { TLS } else { UDP },
            transport: if case.tls {
                tls.clone()
            } else {
                Transport::Udp
            },
            srtp: case.tls,
            domain: None,
            username: format!("{}{side}", case.name),
            auth_username: None,
            password: Zeroizing::new(SECRET.into()),
            display_name: None,
        };
        let sound = Arc::new(Sound::default());
        let phone = Phone::start(account, Arc::clone(&sound) as _, Arc::new(Quiet));
        let s = Side { phone, sound };
        s.wait(|s| s.registration == Registration::Online).await;
        s
    }

    async fn wait(&self, f: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let end = tokio::time::Instant::now() + WAIT;
        loop {
            let s = self.phone.snapshot();
            if f(&s) {
                return s;
            }
            // Die Anlage startet noch.
            if matches!(s.registration, Registration::Failed { .. }) {
                self.phone.retry();
            }
            assert!(
                tokio::time::Instant::now() < end,
                "Zustand nicht erreicht: {s:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn call(&self, f: impl Fn(&CallInfo) -> bool) -> CallInfo {
        let s = self.wait(|s| s.call.as_ref().is_some_and(&f)).await;
        s.call.unwrap()
    }

    async fn code(&self) -> String {
        let c = self.call(|c| matches!(c.e2e, E2e::Active { .. })).await;
        match c.e2e {
            E2e::Active { code, verified, .. } => {
                assert!(!verified, "ungeprüft als geprüft gemeldet");
                code
            }
            _ => unreachable!(),
        }
    }

    fn audio(&self) -> CallAudio {
        self.sound.0.lock().unwrap().clone().unwrap()
    }
}

/// Kommt Ton von `from` bei `to` an?
async fn heard(from: &Side, to: &Side) -> bool {
    let (mic, speaker) = (from.audio().mic, to.audio().speaker);
    // Unterwegs Befindliches zählt nicht.
    for _ in 0..15 {
        speaker.take(1_600);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    mic.push(&[8_000; 8_000]);
    let mut loud = false;
    for _ in 0..40 {
        loud |= speaker.take(160).iter().any(|s| s.abs() > 7_000);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    mic.take(8_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    loud
}

async fn run(n: usize, case: &Case, tls: &Transport) {
    let (a, b) = tokio::join!(Side::new(case, "a", tls), Side::new(case, "b", tls));
    let locked = case.name.starts_with("lock");
    // Bei „lock“ verlangt der Anrufer Verschlüsselung, der Angerufene weiß
    // gesperrt noch nicht, was gilt.
    a.phone.dial(&n.to_string(), locked).await.unwrap();
    let id = b.call(|c| c.phase == Phase::Incoming).await.id;
    if !locked && case.name != "open" {
        b.phone.rule(id, Rule::Open);
    }
    b.phone.answer(id).await.unwrap();
    let caller = a.call(|c| c.phase == Phase::Active).await;
    let callee = b.call(|c| c.phase == Phase::Active).await;
    assert_eq!((caller.encrypted, callee.encrypted), (case.tls, case.tls));

    if case.name.starts_with("key") {
        return keys(case, &a, &b, [caller.id, id]).await;
    }

    if case.name == "open" {
        // Gesperrt angenommen, Gegenseite fragt nicht: B bleibt stumm, bis
        // feststeht, dass der Kontakt nichts verlangt.
        assert!(!heard(&b, &a).await, "Mikrofon vor der Prüfung");
        assert!(heard(&a, &b).await);
        b.phone.rule(id, Rule::Open);
        assert!(heard(&b, &a).await && heard(&a, &b).await);
        return hang_up(case, &a, &b, caller.id).await;
    }

    if !locked {
        assert!(heard(&a, &b).await && heard(&b, &a).await, "gewöhnlich");
        a.phone.secure(caller.id);
        if case.convert {
            // Umgewandelt kommt die Anfrage nicht an. A bleibt stumm, bis der
            // Nutzer entscheidet; für B ändert sich nichts.
            a.call(|c| c.e2e == E2e::Failed).await;
            assert_eq!(b.call(|_| true).await.e2e, E2e::Off);
            assert!(!heard(&a, &b).await, "Klartext nach Fehlschlag");
            assert!(heard(&b, &a).await);
            a.phone.release(caller.id);
            assert!(heard(&a, &b).await);
            return hang_up(case, &a, &b, caller.id).await;
        }
        // Eine Anfrage allein ändert für B nichts.
        b.call(|c| c.e2e == E2e::Asked).await;
        assert!(heard(&b, &a).await, "Ton durch Anfrage verändert");
        b.phone.secure(id);
    }

    let (x, y) = tokio::join!(a.code(), b.code());
    assert_eq!(x, y);
    // Entsperrt: Die Pflicht kommt hinzu, die Verschlüsselung bleibt.
    b.phone.rule(id, Rule::Required);
    assert!(heard(&a, &b).await && heard(&b, &a).await, "verschlüsselt");
    assert!(a.phone.key(caller.id, '5').await.is_err(), "Tastenton");
    a.phone.compared(caller.id, x.clone(), true);
    a.call(|c| matches!(c.e2e, E2e::Active { verified: true, .. }))
        .await;
    b.phone.compared(id, x, false);
    b.call(|c| c.e2e == E2e::Mismatch).await;
    assert!(!heard(&b, &a).await && !heard(&a, &b).await, "Abweichung");
    hang_up(case, &a, &b, caller.id).await;
}

/// Beide weisen sich mit ihrem gespeicherten Schlüssel aus: geprüft ohne
/// Codevergleich. Bei „keyx“ hat A einen anderen Schlüssel gespeichert.
async fn keys(case: &Case, a: &Side, b: &Side, [ia, ib]: [u64; 2]) {
    let (x, y) = (
        Arc::new(Identity::generate()),
        Arc::new(Identity::generate()),
    );
    let other = case.name == "keyx";
    let known = if other {
        Identity::generate().key()
    } else {
        y.key()
    };
    a.phone
        .identify(ia, Some(Arc::clone(&x)), Some(vec![known]));
    b.phone.identify(ib, Some(y), Some(vec![x.key()]));
    a.phone.secure(ia);
    b.call(|c| c.e2e == E2e::Asked).await;
    b.phone.secure(ib);
    let checked = |c: &CallInfo| {
        matches!(
            c.e2e,
            E2e::Active {
                verified: true,
                peer: Peer::Known,
                held: false,
                ..
            }
        )
    };
    b.call(checked).await;
    if other {
        let c = a.call(|c| matches!(c.e2e, E2e::Active { .. })).await;
        let E2e::Active {
            code,
            verified: false,
            peer: Peer::Other,
            held: true,
        } = c.e2e
        else {
            panic!("{c:?}")
        };
        assert!(!heard(a, b).await, "Mikrofon trotz anderem Schlüssel");
        a.phone.proceed(ia, code);
        a.call(|c| matches!(c.e2e, E2e::Active { held: false, .. }))
            .await;
    } else {
        a.call(checked).await;
    }
    assert!(heard(a, b).await && heard(b, a).await, "verschlüsselt");
    hang_up(case, a, b, ia).await;
}

async fn hang_up(case: &Case, a: &Side, b: &Side, id: u64) {
    a.phone.hangup(id);
    b.wait(|s| s.call.is_none()).await;
    a.phone.stop().await;
    b.phone.stop().await;
    println!("{}: in Ordnung", case.name);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "braucht ein installiertes Asterisk"]
async fn zwei_telefone_ueber_asterisk() {
    let ca = TestCa::new("SIP Test-CA");
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.root()).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = Transport::Tls(Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ));
    let _pbx = start(&ca);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let runs = CASES.iter().enumerate().map(|(n, c)| {
        let tls = tls.clone();
        (c.name, tokio::spawn(async move { run(n, c, &tls).await }))
    });
    let mut failed = Vec::new();
    for (name, r) in runs.collect::<Vec<_>>() {
        if r.await.is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "fehlgeschlagen: {failed:?}");
}
