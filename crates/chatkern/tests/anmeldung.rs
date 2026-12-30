//! Homeserver finden, anmelden, verbunden bleiben und abmelden gegen einen
//! nachgestellten Matrix-Server.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chatkern::connection::{self, End, Reason, Status, TokenStore};
use chatkern::login::{self, Known, Method};
use chatkern::search::Limit;
use chatkern::{Chat, Error, Session, Tokens};
use testserver::TestCa;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};
use tokio_rustls::TlsAcceptor;
use tresor::{KdfParams, Vault};
use url::Url;

const USER: &str = "@erika:example.org";

fn random() -> String {
    testserver::random_secret()
}

fn vault() -> (tempfile::TempDir, Arc<Vault>, String) {
    let dir = tempfile::tempdir().unwrap();
    let pw = random();
    let v = Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM).unwrap();
    (dir, Arc::new(v), pw)
}

fn tls(ca: &TestCa) -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.root()).unwrap();
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(ring)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// Verhalten und Protokoll des nachgestellten Servers.
#[derive(Default)]
struct World {
    base: Mutex<String>,
    password: String,
    oauth: bool,
    /// Älteres SSO; das Einmal-Token steht in `code`.
    sso: bool,
    /// Kontoname, den der Server nach der Anmeldung nennt.
    other: AtomicBool,
    /// Gültiges Token; alle anderen gelten als unbekannt.
    access: Mutex<String>,
    refresh: Mutex<String>,
    /// Anfragen als „METHODE Pfad“.
    log: Mutex<Vec<String>>,
    code: Mutex<String>,
    broken: AtomicBool,
    refreshed: AtomicUsize,
    /// Hält Antworten auf Anfragen mit diesem Anfang zurück.
    hold: Mutex<Option<&'static str>>,
    release: Notify,
}

impl World {
    fn seen(&self, what: &str) -> usize {
        let l = self.log.lock().unwrap();
        l.iter().filter(|l| l.starts_with(what)).count()
    }

    fn answer(&self, line: &str, auth: Option<&str>, body: &str) -> (u16, String) {
        let (method, target) = line.split_once(' ').unwrap();
        let path = target.split('?').next().unwrap();
        self.log.lock().unwrap().push(format!("{method} {target}"));
        let base = self.base.lock().unwrap().clone();
        if self.broken.load(Ordering::SeqCst) {
            return (502, "{}".into());
        }
        let ok = |s: String| (200, s);
        let form: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        let field = |k: &str| {
            let f = form.iter().find(|(n, _)| n == k);
            f.map(|(_, v)| v.clone()).unwrap_or_default()
        };
        match path {
            "/.well-known/matrix/client" => {
                return ok(format!(r#"{{"m.homeserver":{{"base_url":"{base}"}}}}"#));
            }
            "/_matrix/client/versions" => return ok(r#"{"versions":["v1.11","v1.15"]}"#.into()),
            "/_matrix/client/v1/auth_metadata" if self.oauth => {
                return ok(format!(
                    r#"{{"issuer":"{base}/","authorization_endpoint":"{base}/authorize","token_endpoint":"{base}/token","registration_endpoint":"{base}/register","revocation_endpoint":"{base}/revoke","response_types_supported":["code"],"response_modes_supported":["query","fragment"],"grant_types_supported":["authorization_code","refresh_token"],"code_challenge_methods_supported":["S256"]}}"#
                ));
            }
            "/_matrix/client/v3/login" if method == "GET" => {
                let sso = if self.sso {
                    r#"{"type":"m.login.sso"},{"type":"m.login.token"}"#
                } else {
                    ""
                };
                let pw = if self.sso && self.password.is_empty() {
                    ""
                } else {
                    r#"{"type":"m.login.password"}"#
                };
                let sep = if sso.is_empty() || pw.is_empty() {
                    ""
                } else {
                    ","
                };
                return ok(format!(r#"{{"flows":[{sso}{sep}{pw}]}}"#));
            }
            "/_matrix/client/v3/login" => {
                let v: serde_json::Value = serde_json::from_str(body).unwrap();
                let good = match v["type"].as_str() {
                    Some("m.login.token") => {
                        // Gilt nur einmal.
                        let code = std::mem::replace(&mut *self.code.lock().unwrap(), random());
                        self.sso && v["token"] == code.as_str()
                    }
                    _ => v["password"] == self.password.as_str(),
                };
                if !good {
                    return (403, r#"{"errcode":"M_FORBIDDEN","error":"x"}"#.into());
                }
                let device = v["device_id"].as_str().unwrap_or("GERAET1").to_owned();
                let access = random();
                *self.access.lock().unwrap() = access.clone();
                return ok(format!(
                    r#"{{"user_id":"{}","device_id":"{device}","access_token":"{access}"}}"#,
                    self.user()
                ));
            }
            "/register" => {
                assert!(body.contains(r#""application_type":"native""#), "{body}");
                assert!(body.contains("http://127.0.0.1:"), "{body}");
                return (201, r#"{"client_id":"app-1"}"#.into());
            }
            "/token" => {
                let good = match field("grant_type").as_str() {
                    "authorization_code" => {
                        assert!(!field("code_verifier").is_empty(), "ohne PKCE");
                        field("code") == *self.code.lock().unwrap()
                    }
                    "refresh_token" => {
                        self.refreshed.fetch_add(1, Ordering::SeqCst);
                        field("refresh_token") == *self.refresh.lock().unwrap()
                    }
                    _ => false,
                };
                if !good || field("client_id") != "app-1" {
                    return (400, r#"{"error":"invalid_grant"}"#.into());
                }
                let (a, r) = (random(), random());
                *self.access.lock().unwrap() = a.clone();
                *self.refresh.lock().unwrap() = r.clone();
                return ok(format!(
                    r#"{{"access_token":"{a}","refresh_token":"{r}","token_type":"Bearer","expires_in":300}}"#
                ));
            }
            "/revoke" => {
                *self.access.lock().unwrap() = random();
                return ok("{}".into());
            }
            _ => {}
        }
        if auth != Some(format!("Bearer {}", self.access.lock().unwrap()).as_str()) {
            return (401, r#"{"errcode":"M_UNKNOWN_TOKEN","error":"x"}"#.into());
        }
        match path {
            "/_matrix/client/v3/account/whoami" => {
                // Ein OAuth-Gerät steht im angeforderten Bereich; der Client
                // wählt es selbst.
                ok(format!(r#"{{"user_id":"{}"}}"#, self.user()))
            }
            "/_matrix/client/v3/sync" => ok(r#"{"next_batch":"s1"}"#.into()),
            "/_matrix/client/v3/keys/upload" => ok(r#"{"one_time_key_counts":{}}"#.into()),
            "/_matrix/client/v3/logout" => {
                *self.access.lock().unwrap() = random();
                ok("{}".into())
            }
            _ => (404, r#"{"errcode":"M_NOT_FOUND","error":"x"}"#.into()),
        }
    }

    fn user(&self) -> &str {
        match self.other.load(Ordering::SeqCst) {
            true => "@fremd:example.org",
            false => USER,
        }
    }
}

async fn start(ca: &TestCa, world: World) -> (Arc<World>, Url) {
    let acceptor = TlsAcceptor::from(ca.server_config(&["localhost"]));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "https://localhost:{}",
        listener.local_addr().unwrap().port()
    );
    let world = Arc::new(world);
    *world.base.lock().unwrap() = base.clone();
    *world.access.lock().unwrap() = random();
    let w = Arc::clone(&world);
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, w) = (acceptor.clone(), Arc::clone(&w));
            tokio::spawn(async move {
                let Ok(mut s) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, len) = loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                    let len: usize = header(&head, "content-length")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        buf.drain(..end + 4);
                        break (head, len);
                    }
                };
                let line = head.lines().next().unwrap().replace(" HTTP/1.1", "");
                let body = String::from_utf8_lossy(&buf[..len]).into_owned();
                let (status, out) = w.answer(&line, header(&head, "authorization"), &body);
                let held = w.hold.lock().unwrap().is_some_and(|h| line.starts_with(h));
                if held {
                    w.release.notified().await;
                }
                let r = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });
    (world, Url::parse(&base).unwrap())
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// Spielt den Browser: ruft die Rückkehradresse aus der Anmeldeseite auf.
fn browser(world: &Arc<World>, url: &Url, state: Option<&str>) {
    let q: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let get = |k: &str| q.iter().find(|(n, _)| n == k).unwrap().1.clone();
    assert_eq!(get("code_challenge_method"), "S256");
    let back = Url::parse(&get("redirect_uri")).unwrap();
    assert_eq!(back.host_str(), Some("127.0.0.1"));
    let code = random();
    *world.code.lock().unwrap() = code.clone();
    let good = get("state");
    let states = match state {
        Some(s) => vec![s.to_owned()],
        // Erst eine fremde Anfrage: Sie darf die Anmeldung nicht stören.
        None => vec!["fremd".to_owned(), good],
    };
    tokio::spawn(async move {
        for s in states {
            let mut c = TcpStream::connect(("127.0.0.1", back.port().unwrap()))
                .await
                .unwrap();
            let r = format!("GET /?code={code}&state={s} HTTP/1.1\r\nHost: x\r\n\r\n");
            c.write_all(r.as_bytes()).await.unwrap();
            let mut out = String::new();
            c.read_to_string(&mut out).await.unwrap();
        }
    });
}

fn known(s: &Session) -> Option<Known<'_>> {
    Some(Known {
        user_id: &s.user_id,
        device_id: &s.device_id,
    })
}

/// Sammelt den Verlauf des Status ohne Wiederholungen.
#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<Status>>>);

impl Trace {
    fn push(&self, s: Status) {
        let mut l = self.0.lock().unwrap();
        if l.last() != Some(&s) {
            l.push(s);
        }
    }

    async fn until(&self, want: Status) {
        for _ in 0..400 {
            if self.0.lock().unwrap().last() == Some(&want) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{want:?} blieb aus: {:?}", self.0.lock().unwrap());
    }
}

#[derive(Default)]
struct Ring(Mutex<Option<Tokens>>);

impl TokenStore for Ring {
    fn load(&self) -> Option<Tokens> {
        self.0.lock().unwrap().clone()
    }
    fn save(&self, t: &Tokens) -> bool {
        *self.0.lock().unwrap() = Some(t.clone());
        true
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn findet_homeserver_und_anmeldeart() {
    let ca = TestCa::new("Test-CA");
    let (w, url) = start(&ca, World::default()).await;
    let port = url.port().unwrap();
    let s = login::discover(&format!("localhost:{port}"), tls(&ca))
        .await
        .unwrap();
    assert_eq!((s.homeserver, s.method), (url.clone(), Method::Password));
    let s = login::discover(&format!("@erika:localhost:{port}"), tls(&ca))
        .await
        .unwrap();
    assert_eq!(s.user, Some(format!("@erika:localhost:{port}")));

    let oauth = World {
        oauth: true,
        ..World::default()
    };
    let (_w, o) = start(&ca, oauth).await;
    let s = login::discover(o.as_str(), tls(&ca)).await.unwrap();
    assert_eq!(s.method, Method::Browser);

    // Kein Matrix-Server, falsches Zertifikat, nicht erreichbar.
    w.broken.store(true, Ordering::SeqCst);
    let r = login::discover(url.as_str(), tls(&ca)).await;
    assert!(matches!(r, Err(Error::NoServer)), "{r:?}");
    let r = login::discover(o.as_str(), tls(&TestCa::new("Fremd"))).await;
    assert!(matches!(r, Err(Error::Certificate)), "{r:?}");
    let r = login::discover("https://localhost:1", tls(&ca)).await;
    assert!(matches!(r, Err(Error::Connect)), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn passwort_verbinden_sperren_abmelden() {
    let ca = TestCa::new("Test-CA");
    let password = random();
    let world = World {
        password: password.clone(),
        ..World::default()
    };
    let (w, url) = start(&ca, world).await;
    let (_d, v, pw) = vault();
    let chat = Chat::open(v.clone(), &url, tls(&ca), Limit::None)
        .await
        .unwrap();
    let r = login::with_password(&chat, "erika", &random(), None).await;
    assert!(matches!(r, Err(Error::BadLogin)));
    let s = login::with_password(&chat, "erika", &password, None)
        .await
        .unwrap();
    assert_eq!(
        (s.user_id.as_str(), s.device_id.as_str()),
        (USER, "GERAET1")
    );
    assert!(s.client_id.is_none());

    // Entsperrt: verbunden, bei Störung gelb, danach wieder grün.
    let t = Trace::default();
    let retry = Arc::new(Notify::new());
    let chat = Arc::new(chat);
    let run = |chat: Arc<Chat>, t: Trace| {
        let retry = Arc::clone(&retry);
        tokio::spawn(async move { connection::run(&chat, &retry, |s| t.push(s)).await })
    };
    let task = run(Arc::clone(&chat), t.clone());
    t.until(Status::Online).await;
    w.broken.store(true, Ordering::SeqCst);
    t.until(Status::Connecting).await;
    w.broken.store(false, Ordering::SeqCst);
    retry.notify_one();
    t.until(Status::Online).await;

    // Sperre beendet den Abgleich.
    v.lock();
    let end = tokio::time::timeout(Duration::from_secs(10), task).await;
    assert_eq!(end.unwrap().unwrap(), End::Stopped);
    drop(chat);

    // Gesperrt: nur die Prüfung der Sitzung, kein Abgleich, keine Schlüssel.
    w.log.lock().unwrap().clear();
    let locked = Trace::default();
    let (stop, rx) = watch::channel(false);
    let (l, s2, c) = (locked.clone(), s.clone(), tls(&ca));
    let task = tokio::spawn(async move {
        connection::run_locked(
            &s2,
            c,
            &Ring::default(),
            rx,
            |s| l.push(s),
            connection::LOCKED_TICK,
            None,
        )
        .await
    });
    locked.until(Status::Online).await;
    stop.send(true).unwrap();
    assert_eq!(task.await.unwrap().unwrap(), End::Stopped);
    assert_eq!(
        *w.log.lock().unwrap(),
        ["GET /_matrix/client/v3/account/whoami"]
    );

    // Entsperrt weiter mit derselben Sitzung, dann abmelden.
    v.unlock(&pw).unwrap();
    let chat = Chat::open(v.clone(), &url, tls(&ca), Limit::None)
        .await
        .unwrap();
    chat.restore(&s).await.unwrap();
    assert_eq!(chat.session().unwrap(), s);
    chat.probe().await.unwrap();
    chat.logout().await.unwrap();
    assert_eq!(w.seen("POST /_matrix/client/v3/logout"), 1);

    // Der Server kennt die Sitzung nicht mehr.
    let t = Trace::default();
    let end = run(Arc::new(chat), t.clone()).await.unwrap();
    assert_eq!(end, End::SignedOut { keep: false });
    t.until(Status::Failed(Reason::SignedOut)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn erneut_anmelden_nur_mit_demselben_konto() {
    let ca = TestCa::new("Test-CA");
    let password = random();
    let world = World {
        password: password.clone(),
        ..World::default()
    };
    let (w, url) = start(&ca, world).await;
    let (_d, v, _) = vault();
    let open = || Chat::open(v.clone(), &url, tls(&ca), Limit::None);
    let chat = open().await.unwrap();
    let s = login::with_password(&chat, "erika", &password, None)
        .await
        .unwrap();
    drop(chat);
    // Gleiches Gerät, neues Token.
    let chat = open().await.unwrap();
    let again = login::with_password(&chat, "erika", &password, known(&s))
        .await
        .unwrap();
    assert_eq!(again.device_id, s.device_id);
    assert_ne!(again.tokens, s.tokens);
    drop(chat);
    w.other.store(true, Ordering::SeqCst);
    let chat = open().await.unwrap();
    let r = login::with_password(&chat, "fremd", &password, known(&s)).await;
    assert!(r.is_err());
}

/// Spielt Browser und Homeserver beim älteren SSO: hängt das Einmal-Token an
/// die Rückkehradresse.
fn sso_browser(world: &Arc<World>, url: &Url) {
    assert_eq!(url.path(), "/_matrix/client/v3/login/sso/redirect");
    let back = url.query_pairs().find(|(k, _)| k == "redirectUrl").unwrap();
    let back = Url::parse(&back.1).unwrap();
    assert_eq!(back.host_str(), Some("127.0.0.1"));
    let code = random();
    *world.code.lock().unwrap() = code.clone();
    tokio::spawn(async move {
        let port = back.port().unwrap();
        // Erst fremde Anfragen: ohne und mit falschem `state`.
        let own = back.query().unwrap().to_owned();
        for q in ["x=1".to_owned(), "state=fremd".to_owned(), own] {
            let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let r = format!("GET /?{q}&loginToken={code} HTTP/1.1\r\nHost: x\r\n\r\n");
            c.write_all(r.as_bytes()).await.unwrap();
            let mut out = String::new();
            c.read_to_string(&mut out).await.unwrap();
        }
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn aelteres_sso_im_browser() {
    let ca = TestCa::new("Test-CA");
    let both = World {
        sso: true,
        password: random(),
        ..World::default()
    };
    let (_w, url) = start(&ca, both).await;
    let s = login::discover(url.as_str(), tls(&ca)).await.unwrap();
    assert_eq!(s.method, Method::Choice);

    let world = World {
        sso: true,
        ..World::default()
    };
    let (w, url) = start(&ca, world).await;
    let s = login::discover(url.as_str(), tls(&ca)).await.unwrap();
    assert_eq!(s.method, Method::Browser);

    let (_d, v, _) = vault();
    let open = || Chat::open(v.clone(), &url, tls(&ca), Limit::None);
    let chat = open().await.unwrap();
    let r = login::with_browser(&chat, None, None, |_| false).await;
    assert!(matches!(r, Err(Error::Browser)));
    let s = login::with_browser(&chat, None, None, |u| {
        sso_browser(&w, u);
        true
    })
    .await
    .unwrap();
    assert_eq!(s.user_id, USER);
    assert!(s.client_id.is_none());
    drop(chat);

    // Erneut anmelden behält das Gerät; ein anderes Konto wird abgelehnt.
    let chat = open().await.unwrap();
    let again = login::with_browser(&chat, None, known(&s), |u| {
        sso_browser(&w, u);
        true
    })
    .await
    .unwrap();
    assert_eq!(again.device_id, s.device_id);
    drop(chat);
    w.other.store(true, Ordering::SeqCst);
    let chat = open().await.unwrap();
    let r = login::with_browser(&chat, None, known(&s), |u| {
        sso_browser(&w, u);
        true
    })
    .await;
    assert!(r.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_anmelden_und_token_erneuern() {
    let ca = TestCa::new("Test-CA");
    let world = World {
        oauth: true,
        ..World::default()
    };
    let (w, url) = start(&ca, world).await;
    let (_d, v, _) = vault();
    let chat = Chat::open(v.clone(), &url, tls(&ca), Limit::None)
        .await
        .unwrap();
    let ring = Arc::new(Ring::default());
    let r = Arc::clone(&ring);
    chat.on_new_tokens(Box::new(move |t| r.save(t))).unwrap();

    // Browser lässt sich nicht öffnen.
    let r = login::with_browser(&chat, None, None, |_| false).await;
    assert!(matches!(r, Err(Error::Browser)));
    let b = Arc::clone(&w);
    let s = login::with_browser(&chat, Some(USER), None, |u| {
        browser(&b, u, None);
        true
    })
    .await
    .unwrap();
    assert_eq!(s.user_id, USER);
    assert_eq!(s.client_id.as_deref(), Some("app-1"));
    assert!(s.tokens.refresh.is_some());

    // Entsperrt: Ein abgelaufenes Token wird erneuert und gespeichert.
    *w.access.lock().unwrap() = random();
    let t = Trace::default();
    let chat = Arc::new(chat);
    let (c, t2) = (Arc::clone(&chat), t.clone());
    let task =
        tokio::spawn(async move { connection::run(&c, &Notify::new(), |s| t2.push(s)).await });
    t.until(Status::Online).await;
    let new = ring.load().unwrap();
    assert_ne!(new, s.tokens);
    assert_eq!(w.refreshed.load(Ordering::SeqCst), 1);
    v.lock();
    task.await.unwrap();
    drop(chat);

    // Gesperrt mit dem alten Token gestartet: Erst gilt das gespeicherte,
    // ohne die Erneuerung zweimal zu verbrauchen.
    let locked = |s: Session| {
        let (t, ring, c) = (Trace::default(), Arc::clone(&ring), tls(&ca));
        let (stop, rx) = watch::channel(false);
        let t2 = t.clone();
        let task = tokio::spawn(async move {
            connection::run_locked(
                &s,
                c,
                &*ring,
                rx,
                |s| t2.push(s),
                connection::LOCKED_TICK,
                None,
            )
            .await
        });
        (t, stop, task)
    };
    let (t, stop, task) = locked(s.clone());
    t.until(Status::Online).await;
    assert_eq!(w.refreshed.load(Ordering::SeqCst), 1);
    stop.send(true).unwrap();
    task.await.unwrap().unwrap();

    // Abgelaufen: gesperrt erneuert und gespeichert.
    *w.access.lock().unwrap() = random();
    let (t, stop, task) = locked(s.clone());
    t.until(Status::Online).await;
    assert_eq!(w.refreshed.load(Ordering::SeqCst), 2);
    assert_ne!(ring.load().unwrap(), new);
    stop.send(true).unwrap();
    task.await.unwrap().unwrap();

    // Server beendet die Sitzung.
    *w.access.lock().unwrap() = random();
    *w.refresh.lock().unwrap() = random();
    let (t, _stop, task) = locked(s);
    let end = task.await.unwrap().unwrap();
    assert!(matches!(end, End::SignedOut { .. }));
    t.until(Status::Failed(Reason::SignedOut)).await;
}

/// Nach Anmeldung und Entsperren richtet das SDK im Hintergrund die Schlüssel
/// ein. Eine Sperre dazwischen beendet auch das.
#[tokio::test(flavor = "multi_thread")]
async fn sperre_beendet_das_einrichten_im_hintergrund() {
    const FIRST: &str = "POST /_matrix/client/v3/keys/";
    let ca = TestCa::new("Test-CA");
    let world = World {
        password: random(),
        ..World::default()
    };
    let (w, url) = start(&ca, world).await;
    let mut session = None;
    // Erst die Anmeldung, dann die gespeicherte Sitzung.
    for _ in 0..2 {
        let (_d, v, _) = vault();
        let chat = Chat::open(v.clone(), &url, tls(&ca), Limit::None)
            .await
            .unwrap();
        w.log.lock().unwrap().clear();
        *w.hold.lock().unwrap() = Some(FIRST);
        session = Some(match &session {
            None => login::with_password(&chat, USER, &w.password, None)
                .await
                .unwrap(),
            Some(s) => {
                chat.restore(s).await.unwrap();
                Session::clone(s)
            }
        });
        for _ in 0..400 {
            if w.seen(FIRST) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(w.seen(FIRST) > 0);
        v.lock();
        chat.close();
        // Die Antwort kommt erst nach der Sperre.
        w.log.lock().unwrap().clear();
        *w.hold.lock().unwrap() = None;
        w.release.notify_waiters();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(*w.log.lock().unwrap(), Vec::<String>::new());
    }
}

/// Anmelden, verbinden, sperren, gesperrt prüfen, weiterlesen, abmelden an
/// einem echten Homeserver mit offener Registrierung. Aufruf:
/// `SMC_MATRIX_TEST=127.0.0.1:8008 cargo test -p chatkern -- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn anmeldung_an_einem_homeserver() {
    use matrix_sdk::ruma::api::client::account::register::v3::Request as Register;
    use matrix_sdk::ruma::api::client::uiaa::{AuthData, Dummy};

    let ca = TestCa::new("Test-CA");
    let upstream = std::env::var("SMC_MATRIX_TEST").unwrap();
    let acceptor = TlsAcceptor::from(ca.server_config(&["localhost"]));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&paths);
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, upstream) = (acceptor.clone(), upstream.clone());
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let Ok(a) = acceptor.accept(tcp).await else {
                    return;
                };
                let b = TcpStream::connect(upstream).await.unwrap();
                let (mut ar, mut aw) = tokio::io::split(a);
                let (mut br, mut bw) = b.into_split();
                let up = async {
                    let mut buf = [0u8; 16 * 1024];
                    while let Ok(n @ 1..) = ar.read(&mut buf).await {
                        let text = String::from_utf8_lossy(&buf[..n]);
                        if let Some(l) = text.lines().next().filter(|l| l.contains(" HTTP/1.1")) {
                            seen.lock().unwrap().push(l.to_owned());
                        }
                        if bw.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                };
                let down = tokio::io::copy(&mut br, &mut aw);
                tokio::select! { _ = up => {}, _ = down => {} }
            });
        }
    });
    let input = format!("https://localhost:{port}");
    let found = login::discover(&input, tls(&ca)).await.unwrap();
    assert_eq!(found.method, Method::Password);

    let (_h, hv, _) = vault();
    let helper = Chat::open(hv, &found.homeserver, tls(&ca), Limit::None)
        .await
        .unwrap();
    let (name, password) = (format!("erika{}", &random()[..8]).to_lowercase(), random());
    let mut r = Register::new();
    r.username = Some(name.clone());
    r.password = Some(password.clone());
    r.auth = Some(AuthData::Dummy(Dummy::new()));
    let reg = helper.client().unwrap().matrix_auth().register(r).await;
    reg.unwrap();

    let (_d, v, pw) = vault();
    let open = || Chat::open(v.clone(), &found.homeserver, tls(&ca), Limit::None);
    let chat = open().await.unwrap();
    let r = login::with_password(&chat, &name, &random(), None).await;
    assert!(matches!(r, Err(Error::BadLogin)));
    let s = login::with_password(&chat, &name, &password, None)
        .await
        .unwrap();
    let connected = |chat: Chat| {
        let t = Trace::default();
        let t2 = t.clone();
        let task =
            tokio::spawn(
                async move { connection::run(&chat, &Notify::new(), |s| t2.push(s)).await },
            );
        (t, task)
    };
    let (t, task) = connected(chat);
    t.until(Status::Online).await;
    v.lock();
    task.abort();
    let _ = task.await;

    // Was vor der Sperre schon unterwegs war, kommt noch an.
    tokio::time::sleep(Duration::from_millis(200)).await;
    paths.lock().unwrap().clear();
    let locked = Trace::default();
    let (stop, rx) = watch::channel(false);
    let (l, s2, c) = (locked.clone(), s.clone(), tls(&ca));
    let task = tokio::spawn(async move {
        connection::run_locked(
            &s2,
            c,
            &Ring::default(),
            rx,
            |s| l.push(s),
            connection::LOCKED_TICK,
            None,
        )
        .await
    });
    locked.until(Status::Online).await;
    stop.send(true).unwrap();
    task.await.unwrap().unwrap();
    let asked = paths.lock().unwrap().clone();
    let only_whoami = asked.iter().all(|l| l.contains("/account/whoami"));
    assert!(only_whoami && !asked.is_empty(), "{asked:?}");

    v.unlock(&pw).unwrap();
    let chat = open().await.unwrap();
    chat.restore(&s).await.unwrap();
    let (t, task) = connected(chat);
    t.until(Status::Online).await;
    task.abort();
    let _ = task.await;
    let chat = open().await.unwrap();
    chat.restore(&s).await.unwrap();
    chat.logout().await.unwrap();
    let (t, task) = connected(chat);
    assert_eq!(task.await.unwrap(), End::SignedOut { keep: false });
    t.until(Status::Failed(Reason::SignedOut)).await;
    chatkern::clear(&v).unwrap();
}
