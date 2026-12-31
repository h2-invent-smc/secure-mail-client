//! Räume und Nachrichten: zwei Nutzer an einem echten Homeserver. Aufruf:
//! `SMC_MATRIX_TEST=127.0.0.1:8008 cargo test -p chatkern -- --ignored`

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chatkern::alerts::{self, Alert, What};
use chatkern::connection::{self, Status};
use chatkern::files::{Kind, Outgoing, Picture};
use chatkern::manage::{self, Details, Mode, New, Role};
use chatkern::rooms::{self, Room};
use chatkern::search::{self, Limit, Plan, Progress, Range};
use chatkern::spaces::{self, Space};
use chatkern::timeline::{Change, Delivery, Item, Message, Style, Timeline};
use chatkern::trust::{self, Cancelled, Compare, Device, Known, Recovery, Reset, Stage, With};
use chatkern::{Chat, Error, login};
use matrix_sdk::ruma::EventId;
use matrix_sdk::ruma::api::client::account::register::v3::Request as Register;
use matrix_sdk::ruma::api::client::message::send_message_event::v3::Request as SendMessage;
use matrix_sdk::ruma::api::client::room::create_room::v3::Request as CreateRoom;
use matrix_sdk::ruma::api::client::uiaa::{AuthData, Dummy};
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
use matrix_sdk::ruma::push::{PredefinedOverrideRuleId, RuleKind};
use testserver::TestCa;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tresor::{KdfParams, Vault};
use url::Url;

fn random() -> String {
    testserver::random_secret()
}

fn vault() -> (tempfile::TempDir, Arc<Vault>) {
    let dir = tempfile::tempdir().unwrap();
    let v = Vault::create(&dir.path().join("t"), &random(), KdfParams::MINIMUM).unwrap();
    (dir, Arc::new(v))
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

/// TLS vor einem Homeserver, der nur Klartext spricht. `up` = false trennt.
async fn tls_front(ca: &TestCa, up: tokio::sync::watch::Receiver<bool>) -> Url {
    let upstream = std::env::var("SMC_MATRIX_TEST").unwrap();
    let acceptor = TlsAcceptor::from(ca.server_config(&["localhost"]));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, upstream) = (acceptor.clone(), upstream.clone());
            let mut up = up.clone();
            tokio::spawn(async move {
                if !*up.borrow() {
                    return;
                }
                let Ok(mut a) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut b = TcpStream::connect(upstream).await.unwrap();
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut a, &mut b) => {}
                    _ = up.wait_for(|u| !u) => {}
                }
            });
        }
    });
    Url::parse(&format!("https://localhost:{port}")).unwrap()
}

/// Wie [`tls_front`]. Mit `held` bleiben die Antworten des Servers liegen.
async fn slow_front(ca: &TestCa, held: tokio::sync::watch::Receiver<bool>) -> Url {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let upstream = std::env::var("SMC_MATRIX_TEST").unwrap();
    let acceptor = TlsAcceptor::from(ca.server_config(&["localhost"]));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, upstream) = (acceptor.clone(), upstream.clone());
            let mut held = held.clone();
            tokio::spawn(async move {
                let Ok(a) = acceptor.accept(tcp).await else {
                    return;
                };
                let (mut ar, mut aw) = tokio::io::split(a);
                let b = TcpStream::connect(upstream).await.unwrap();
                let (mut br, mut bw) = b.into_split();
                let answers = async {
                    let mut buf = vec![0; 16_384];
                    loop {
                        let n = br.read(&mut buf).await.unwrap_or(0);
                        if n == 0 || held.wait_for(|h| !h).await.is_err() {
                            return;
                        }
                        if aw.write_all(&buf[..n]).await.is_err() {
                            return;
                        }
                    }
                };
                tokio::select! {
                    () = answers => {}
                    _ = tokio::io::copy(&mut ar, &mut bw) => {}
                }
            });
        }
    });
    Url::parse(&format!("https://localhost:{port}")).unwrap()
}

/// Ein Nutzer mit laufender Verbindung.
struct User {
    _dir: tempfile::TempDir,
    vault: Arc<Vault>,
    chat: Arc<Chat>,
    id: String,
    password: String,
    status: Arc<Mutex<Vec<Status>>>,
    rooms: Arc<Mutex<Vec<Room>>>,
    asked: Arc<Mutex<Vec<Compare>>>,
    tasks: Vec<JoinHandle<()>>,
}

impl User {
    async fn new(ca: &TestCa, url: &Url, name: &str) -> User {
        let (dir, vault) = vault();
        let chat = Chat::open(vault.clone(), url, tls(ca), Limit::Two)
            .await
            .unwrap();
        let client = chat.client().unwrap();
        let mut r = Register::new();
        r.username = Some(format!("{name}{}", &random()[..8]).to_lowercase());
        let password = random();
        r.password = Some(password.clone());
        r.auth = Some(AuthData::Dummy(Dummy::new()));
        let reg = client.matrix_auth().register(r).await;
        reg.unwrap();
        let e = client.encryption();
        e.wait_for_e2ee_initialization_tasks().await;
        client.account().set_display_name(Some(name)).await.unwrap();
        User::run(dir, vault, chat, password)
    }

    /// Ein weiteres Gerät desselben Kontos.
    async fn device(&self, ca: &TestCa, url: &Url) -> User {
        let (dir, vault) = vault();
        let chat = Chat::open(vault.clone(), url, tls(ca), Limit::Two)
            .await
            .unwrap();
        login::with_password(&chat, &self.id, &self.password, None)
            .await
            .unwrap();
        User::run(dir, vault, chat, self.password.clone())
    }

    fn run(dir: tempfile::TempDir, vault: Arc<Vault>, chat: Chat, password: String) -> User {
        let mut u = User {
            _dir: dir,
            vault,
            id: chat.client().unwrap().user_id().unwrap().to_string(),
            chat: Arc::new(chat),
            password,
            status: Arc::default(),
            rooms: Arc::default(),
            asked: Arc::default(),
            tasks: Vec::new(),
        };
        let (c, s) = (u.chat.clone(), u.status.clone());
        u.tasks.push(tokio::spawn(async move {
            connection::run(&c, &Notify::new(), |x| s.lock().unwrap().push(x)).await;
        }));
        let (c, l) = (u.chat.clone(), u.rooms.clone());
        u.tasks.push(tokio::spawn(async move {
            rooms::watch(&c, |r| *l.lock().unwrap() = r.to_vec()).await;
        }));
        let (c, l) = (u.chat.clone(), u.asked.clone());
        u.tasks.push(tokio::spawn(async move {
            trust::requests(&c, |r| l.lock().unwrap().push(r)).await;
        }));
        u
    }

    /// Die nächste Anfrage zum Vergleichen, von außen gestellt.
    async fn asked(&self) -> Running {
        let find = || self.asked.lock().unwrap().pop();
        Running::new(self, wait("Anfrage", find, String::new).await)
    }

    async fn ask(&self, with: With<'_>) -> Running {
        Running::new(self, Compare::ask(&self.chat, with).await.unwrap())
    }

    async fn device_is(&self, d: Device) {
        for _ in 0..200 {
            if trust::trust(&self.chat).await.unwrap().device == d {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{d:?}: {:?}", trust::trust(&self.chat).await);
    }

    async fn room(&self, what: &str, f: impl Fn(&Room) -> bool) -> Room {
        let find = || self.rooms.lock().unwrap().iter().find(|r| f(r)).cloned();
        wait(what, find, || format!("{:?}", self.rooms.lock().unwrap())).await
    }

    /// Der Raum ist aus der Liste verschwunden.
    async fn gone(&self, id: &str) {
        let gone = || {
            let l = self.rooms.lock().unwrap();
            (!l.iter().any(|r| r.id == id)).then_some(())
        };
        wait("Raum weg", gone, || {
            format!("{:?}", self.rooms.lock().unwrap())
        })
        .await;
    }

    async fn open(&self, id: &str) -> View {
        self.at(id, None).await
    }

    async fn at(&self, id: &str, event: Option<&str>) -> View {
        let t = Timeline::open(&self.chat, id, event).await.unwrap();
        t.shown(&self.chat);
        view(self, t)
    }
}

/// Folgt einem geöffneten Verlauf.
fn view(u: &User, t: Timeline) -> View {
    let t = Arc::new(t);
    let items: Arc<Mutex<Vec<Item>>> = Arc::default();
    let (t2, c, i) = (t.clone(), u.chat.clone(), items.clone());
    let task = tokio::spawn(async move {
        t2.follow(&c, |changes| apply(&mut i.lock().unwrap(), changes))
            .await;
    });
    View { t, items, task }
}

impl Drop for User {
    fn drop(&mut self) {
        self.tasks.iter().for_each(JoinHandle::abort);
    }
}

/// Ein laufender Vergleich mit seinen Schritten.
struct Running {
    c: Arc<Compare>,
    stages: Arc<Mutex<Vec<Stage>>>,
}

impl Running {
    fn new(u: &User, c: Compare) -> Running {
        let (c, stages) = (Arc::new(c), Arc::<Mutex<Vec<Stage>>>::default());
        let (c2, chat, s) = (c.clone(), u.chat.clone(), stages.clone());
        tokio::spawn(async move { c2.follow(&chat, |x| s.lock().unwrap().push(x)).await });
        Running { c, stages }
    }

    async fn emojis(&self) -> Vec<(String, String)> {
        let find = || {
            self.stages.lock().unwrap().iter().find_map(|s| match s {
                Stage::Compare(e) => Some(e.clone()),
                _ => None,
            })
        };
        wait("Symbole", find, || {
            format!("{:?}", self.stages.lock().unwrap())
        })
        .await
    }

    async fn end(&self, stage: Stage) {
        let find = || (self.stages.lock().unwrap().last() == Some(&stage)).then_some(());
        wait("Ende", find, || {
            format!("{:?}", self.stages.lock().unwrap())
        })
        .await;
    }
}

struct View {
    t: Arc<Timeline>,
    items: Arc<Mutex<Vec<Item>>>,
    task: JoinHandle<()>,
}

impl View {
    fn messages(&self) -> Vec<Message> {
        let l = self.items.lock().unwrap();
        l.iter()
            .filter_map(|i| match i {
                Item::Message(m) => Some((**m).clone()),
                _ => None,
            })
            .collect()
    }

    async fn message(&self, what: &str, f: impl Fn(&Message) -> bool) -> Message {
        let find = || self.messages().into_iter().find(|m| f(m));
        wait(what, find, || format!("{:#?}", self.items.lock().unwrap())).await
    }
}

/// Wendet Änderungen so an wie die Oberfläche.
fn apply(l: &mut Vec<Item>, changes: Vec<Change>) {
    for c in changes {
        match c {
            Change::Reset { items } => *l = items,
            Change::Splice { at, remove, items } => {
                l.splice(at..at + remove, items);
            }
        }
    }
}

async fn wait<T>(what: &str, f: impl Fn() -> Option<T>, state: impl Fn() -> String) -> T {
    for _ in 0..600 {
        if let Some(t) = f() {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} blieb aus: {}", state());
}

/// Räume, die niemand geöffnet hat, melden neue Nachrichten: offen und
/// verschlüsselt, zu zweit und in der Gruppe.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn meldet_nachrichten_in_geschlossenen_raeumen() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let url = tls_front(&ca, always).await;
    let anna = User::new(&ca, &url, "Anna").await;
    let bernd = User::new(&ca, &url, "Bernd").await;
    let carla = User::new(&ca, &url, "Carla").await;
    let alerts: Arc<Mutex<Vec<Alert>>> = Arc::default();
    let l = alerts.clone();
    let on = move |a| l.lock().unwrap().push(a);
    alerts::watch(&bernd.chat, on).await.unwrap();

    for (direct, encrypted) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut create = CreateRoom::new();
        create.is_direct = direct;
        create.invite = vec![bernd.id.as_str().try_into().unwrap()];
        if !direct {
            create.name = Some("Gruppe".into());
            create.invite.push(carla.id.as_str().try_into().unwrap());
        }
        let room = anna.chat.client().unwrap().create_room(create).await;
        let room = room.unwrap();
        if encrypted {
            room.enable_encryption().await.unwrap();
        }
        let id = room.room_id().to_string();
        bernd.room("Einladung", |r| r.id == id && r.invited).await;
        rooms::join(&bernd.chat, &id).await.unwrap();
        if !direct {
            carla.room("Einladung", |r| r.id == id && r.invited).await;
            rooms::join(&carla.chat, &id).await.unwrap();
        }
        bernd.room("Raum", |r| r.id == id && !r.invited).await;
        let a = anna.open(&id).await;
        for n in 1..=3 {
            let text = format!("{direct} {encrypted} {n}");
            a.t.send(&anna.chat, &text).await.unwrap();
            let find = || {
                let l = alerts.lock().unwrap();
                l.iter()
                    .any(|a| a.room == id && a.what == What::Text(text.clone()))
                    .then_some(())
            };
            wait(&text, find, || format!("{:?}", alerts.lock().unwrap())).await;
        }
        assert!(alerts.lock().unwrap().iter().all(|a| a.ruled));

        // Mitteilungen im Konto ganz aus, z. B. in einem anderen Programm:
        // Die Nachricht kommt, aber nicht mehr nach den Regeln.
        master(&bernd, true).await;
        a.t.send(&anna.chat, "trotzdem").await.unwrap();
        let find = || {
            let l = alerts.lock().unwrap();
            let is = |a: &&Alert| a.room == id && a.what == What::Text("trotzdem".into());
            l.iter().find(is).cloned()
        };
        let got = wait("ohne Regel", find, || {
            format!("{:?}", alerts.lock().unwrap())
        })
        .await;
        assert!(!got.ruled);

        // Ein stummer Raum bleibt stumm.
        manage::set_mode(&bernd.chat, &id, Mode::Mute)
            .await
            .unwrap();
        bernd.room("stumm", |r| r.id == id && r.muted).await;
        a.t.send(&anna.chat, "leise").await.unwrap();
        let arrived = |r: &Room| r.id == id && r.last.as_ref().is_some_and(|l| l.text == "leise");
        bernd.room("leise", arrived).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let l = std::mem::take(&mut *alerts.lock().unwrap());
        assert!(
            !l.iter().any(|a| a.what == What::Text("leise".into())),
            "{l:?}"
        );
        master(&bernd, false).await;
    }
}

/// Schaltet alle Mitteilungen des Kontos aus oder wieder ein.
async fn master(u: &User, off: bool) {
    let set = u.chat.client().unwrap().notification_settings().await;
    let rule = PredefinedOverrideRuleId::Master;
    set.set_push_rule_enabled(RuleKind::Override, rule.clone(), off)
        .await
        .unwrap();
    // Gilt, sobald der Abgleich es meldet.
    for _ in 0..200 {
        let now = u.chat.client().unwrap().account().push_rules().await;
        let on = now
            .unwrap()
            .get(RuleKind::Override, &rule)
            .unwrap()
            .enabled();
        if on == off {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("Regel kam nicht an");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn zwei_nutzer_schreiben_sich() {
    let ca = TestCa::new("Test-CA");
    let (up, up_rx) = tokio::sync::watch::channel(true);
    let (_up, always) = tokio::sync::watch::channel(true);
    let anna = User::new(&ca, &tls_front(&ca, up_rx).await, "Anna").await;
    let bernd = User::new(&ca, &tls_front(&ca, always).await, "Bernd").await;

    let alerts: Arc<Mutex<Vec<Alert>>> = Arc::default();
    let l = alerts.clone();
    let on = move |a| l.lock().unwrap().push(a);
    alerts::watch(&bernd.chat, on).await.unwrap();

    // Anna lädt Bernd in einen verschlüsselten Direktchat ein.
    let mut create = CreateRoom::new();
    create.invite = vec![bernd.id.as_str().try_into().unwrap()];
    create.is_direct = true;
    let room = anna.chat.client().unwrap().create_room(create).await;
    let room = room.unwrap();
    room.enable_encryption().await.unwrap();
    let id = room.room_id().to_string();
    let invite = bernd.room("Einladung", |r| r.invited).await;
    assert_eq!(invite.avatar, None);
    assert_eq!(
        invite.inviter.unwrap().name,
        format!("Anna ({})", anna.id),
        "die Adresse gehört dazu"
    );
    let err = Timeline::open(&bernd.chat, "!gibtesnicht:x", None).await;
    assert!(matches!(err, Err(Error::NoRoom)));
    rooms::join(&bernd.chat, &id).await.unwrap();
    let r = bernd.room("Raum", |r| !r.invited && r.encrypted).await;
    assert!(r.direct);
    assert_eq!(r.name, "Anna");
    // Nur eine offene Einladung lässt sich annehmen oder ablehnen.
    let again = rooms::decline(&bernd.chat, &id).await;
    assert!(matches!(again, Err(Error::NoRoom)));

    let a = anna.open(&id).await;
    let b = bernd.open(&id).await;
    wait(
        "Beitritt",
        || {
            let l = a.items.lock().unwrap();
            l.iter()
                .any(|i| matches!(i, Item::Info { text, .. } if text == "Bernd ist beigetreten"))
                .then_some(())
        },
        || format!("{:?}", a.items.lock().unwrap()),
    )
    .await;
    a.t.send(&anna.chat, "Hallo Bernd\nzweite Zeile")
        .await
        .unwrap();
    let m = b
        .message("Nachricht", |m| m.text.starts_with("Hallo"))
        .await;
    assert_eq!(m.text, "Hallo Bernd\nzweite Zeile");
    assert_eq!(
        (m.sender.name.as_str(), m.own, m.style),
        ("Anna", false, Style::Text)
    );
    assert_eq!(m.warning, None);
    let r = bernd
        .room("Vorschau", |r| r.unread == 1 && r.last.is_some())
        .await;
    assert_eq!(r.last.unwrap().text, "Hallo Bernd zweite Zeile");

    // Gelesen: Zähler bei Bernd, Haken bei Anna.
    b.t.read(&bernd.chat).await.unwrap();
    bernd.room("gelesen", |r| r.unread == 0).await;
    a.message("Haken", |m| m.own && m.seen).await;

    b.t.send(&bernd.chat, "👍🏽").await.unwrap();
    assert!(a.message("Emoji", |m| m.text == "👍🏽").await.big);

    // Markdown kommt formatiert an, der Link führt zur geprüften Adresse.
    let md = "Ein **Test**: https://example.org/a\n\n```sh\nls\n```";
    a.t.send(&anna.chat, md).await.unwrap();
    let m = b.message("Markdown", |m| m.text == md).await;
    let json = serde_json::to_string(&m.content).unwrap();
    assert!(json.contains(r#"{"t":"strong","c":["Test"]}"#), "{json}");
    assert!(json.contains(r#""code":"ls","lang":"sh""#), "{json}");
    let href = b.t.link(&bernd.chat, &m.key, 1).await.unwrap();
    assert_eq!(href, "https://example.org/a");
    assert!(b.t.link(&bernd.chat, &m.key, 2).await.is_err());

    // Erwähnen: Bernd sieht es hervorgehoben und bekommt eine Meldung.
    let members = a.t.people(&anna.chat).await.unwrap();
    assert_eq!(members.people.len(), 1);
    assert!(members.everyone);
    a.t.send(&anna.chat, "Schau mal, @Bernd!").await.unwrap();
    let named = b.message("Erwähnung", |m| m.text.contains("Schau")).await;
    assert!(named.mentioned);
    let json = serde_json::to_string(&named.content).unwrap();
    assert!(json.contains(&format!(r#""id":"{}""#, bernd.id)), "{json}");
    let find = || {
        let l = alerts.lock().unwrap();
        l.iter()
            .find(|a| a.what == What::Text("Schau mal, @Bernd!".into()))
            .cloned()
    };
    let alert = wait("Meldung", find, || format!("{:?}", alerts.lock().unwrap())).await;
    assert_eq!((alert.sender.as_str(), alert.place), ("Anna", None));

    // Entwürfe überstehen das Schließen des Raums.
    rooms::set_draft(&anna.chat, &id, "halb fert")
        .await
        .unwrap();
    assert_eq!(a.t.draft(&anna.chat).await.unwrap(), "halb fert");
    rooms::set_draft(&anna.chat, &id, " ").await.unwrap();
    assert_eq!(a.t.draft(&anna.chat).await.unwrap(), "");

    // Melden.
    b.t.report(&bernd.chat, &named.key, "Test").await.unwrap();

    // Weiterleiten: Ein Kontakt führt zum vorhandenen Direktchat. Ohne einen
    // entsteht ein verschlüsselter, und die Nachricht geht dorthin.
    let same = rooms::direct(&anna.chat, &bernd.id).await.unwrap();
    assert_eq!(same.room_id(), room.room_id());
    assert!(rooms::direct(&anna.chat, &anna.id).await.is_err());
    assert!(rooms::direct(&anna.chat, "bernd").await.is_err());
    let carla = User::new(&ca, &tls_front(&ca, _up.subscribe()).await, "Carla").await;
    let new = rooms::direct(&bernd.chat, &carla.id).await.unwrap();
    b.t.forward(&bernd.chat, &m.key, &new).await.unwrap();
    let r = bernd
        .room("neuer Direktchat", |r| {
            r.id == new.room_id().as_str() && r.last.is_some()
        })
        .await;
    assert!(r.encrypted && r.last.unwrap().own);
    let c = bernd.open(new.room_id().as_str()).await;
    let m = c.message("weitergeleitet", |m| m.text == md).await;
    assert!(m.own && m.content.is_some());
    let r = carla.room("Einladung", |r| r.invited).await;
    assert_eq!(r.inviter.unwrap().id, bernd.id);
    drop(c);

    // Ein vorhandener Direktchat ohne Verschlüsselung wird nie still benutzt.
    let mut open = CreateRoom::new();
    open.is_direct = true;
    open.invite = vec![carla.id.as_str().try_into().unwrap()];
    let ac = anna.chat.client().unwrap();
    ac.create_room(open).await.unwrap();
    anna.room("offener Direktchat", |r| r.direct && !r.encrypted)
        .await;
    let e = rooms::direct(&anna.chat, &carla.id).await;
    assert!(matches!(e, Err(Error::OpenDirect)), "{e:?}");

    // Ein unbestätigtes Gerät legt keinen Chat an und lädt niemanden ein.
    let (_dir, v) = vault();
    let url = tls_front(&ca, _up.subscribe()).await;
    let second = Chat::open(v, &url, tls(&ca), Limit::None).await.unwrap();
    let sc = second.client().unwrap();
    let auth = sc.matrix_auth();
    auth.login_username(&carla.id, &carla.password)
        .send()
        .await
        .unwrap();
    let e = rooms::direct(&second, &anna.id).await;
    assert!(matches!(e, Err(Error::Unconfirmed)), "{e:?}");
    assert!(sc.rooms().is_empty());

    // Klartext in einem verschlüsselten Raum fällt auf.
    let plain = SendMessage::new(
        room.room_id().to_owned(),
        random().into(),
        &RoomMessageEventContent::text_plain("offen"),
    );
    anna.chat
        .client()
        .unwrap()
        .send(plain.unwrap())
        .await
        .unwrap();
    let m = b.message("Klartext", |m| m.text == "offen").await;
    assert_eq!(m.warning.as_deref(), Some("Nicht verschlüsselt"));

    // Ohne Verbindung wartet die Nachricht und geht danach von selbst hinaus.
    up.send(false).unwrap();
    a.t.send(&anna.chat, "später").await.unwrap();
    let m = a
        .message("Fehler", |m| m.delivery == Delivery::Failed)
        .await;
    assert!(m.error.unwrap().contains("Keine Verbindung"));
    assert!(b.messages().iter().all(|m| m.text != "später"));
    up.send(true).unwrap();
    a.message("gesendet", |m| {
        m.text == "später" && m.delivery == Delivery::Sent
    })
    .await;
    b.message("Nachzügler", |m| m.text == "später").await;

    // Verwerfen, bevor sie hinausgeht.
    up.send(false).unwrap();
    a.t.send(&anna.chat, "doch nicht").await.unwrap();
    let m = a
        .message("Fehler", |m| m.delivery == Delivery::Failed)
        .await;
    a.t.discard(&anna.chat, &m.key).await.unwrap();
    wait(
        "Verwerfen",
        || {
            a.messages()
                .iter()
                .all(|m| m.text != "doch nicht")
                .then_some(())
        },
        || format!("{:?}", a.messages()),
    )
    .await;
    up.send(true).unwrap();

    // Älteres nachladen, seitenweise.
    for n in 0..60 {
        b.t.send(&bernd.chat, &format!("Zeile {n}")).await.unwrap();
    }
    a.message("letzte", |m| m.text == "Zeile 59").await;
    a.task.abort();
    drop(a);
    let a = anna.open(&id).await;
    a.message("letzte", |m| m.text == "Zeile 59").await;
    let mut pages = 0;
    while !a.t.older(&anna.chat).await.unwrap() {
        pages += 1;
        assert!(pages < 20);
    }
    a.message("erste", |m| m.text.starts_with("Hallo")).await;
    let texts: Vec<String> = a.messages().into_iter().map(|m| m.text).collect();
    let lines: Vec<String> = (0..60).map(|n| format!("Zeile {n}")).collect();
    assert!(texts.ends_with(&lines), "{texts:?}");
    let start = || matches!(a.items.lock().unwrap()[0], Item::Start { .. }).then_some(());
    wait("Anfang des Raums", start, String::new).await;

    // Ohne Marke beginnt alles neu; nach dem Verlassen steht sie hinter der
    // letzten gelesenen Nachricht.
    a.t.read(&anna.chat).await.unwrap();
    a.t.leave().await;
    b.t.send(&bernd.chat, "nach der Marke").await.unwrap();
    let marked = || {
        let l = a.items.lock().unwrap();
        let at = l.iter().position(|i| matches!(i, Item::Unread { .. }))?;
        let next = l[at..].iter().find_map(|i| match i {
            Item::Message(m) => Some(m.text.clone()),
            _ => None,
        });
        (next.as_deref() == Some("nach der Marke")).then_some(())
    };
    wait("Marke", marked, || {
        format!("{:?}", a.items.lock().unwrap().last())
    })
    .await;

    // Blockiert: Von Bernd kommt nichts mehr, danach wieder.
    rooms::block(&anna.chat, &bernd.id, true).await.unwrap();
    for _ in 0..200 {
        if rooms::blocked(&anna.chat).await.unwrap() == [bernd.id.clone()] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        rooms::blocked(&anna.chat).await.unwrap(),
        std::slice::from_ref(&bernd.id)
    );
    b.t.send(&bernd.chat, "ungehört").await.unwrap();
    b.message("gesendet", |m| {
        m.text == "ungehört" && m.delivery == Delivery::Sent
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(a.messages().iter().all(|m| m.text != "ungehört"));
    rooms::block(&anna.chat, &bernd.id, false).await.unwrap();

    // Gesperrt: nur die Nachricht, dass es etwas Neues gibt.
    let session = bernd.chat.session().unwrap();
    let news = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (stop, rx) = tokio::sync::watch::channel(false);
    let (n, c) = (news.clone(), tls(&ca));
    let locked = tokio::spawn(async move {
        struct None_;
        impl connection::TokenStore for None_ {
            fn load(&self) -> Option<chatkern::Tokens> {
                None
            }
            fn save(&self, _: &chatkern::Tokens) -> bool {
                true
            }
        }
        let on = || {
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        };
        let tick = Duration::from_millis(200);
        connection::run_locked(&session, c, &None_, rx, |_| {}, tick, Some(&on)).await
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let count = || news.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(count(), 0);
    a.t.send(&anna.chat, "für den Sperrbildschirm")
        .await
        .unwrap();
    wait("Hinweis", || (count() > 0).then_some(()), String::new).await;
    stop.send(true).unwrap();
    locked.await.unwrap().unwrap();

    // Nach der Sperre ändert sich nichts mehr.
    anna.vault.lock();
    let before = a.items.lock().unwrap().len();
    b.t.send(&bernd.chat, "gesperrt").await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(a.items.lock().unwrap().len(), before);
    let r = a.t.send(&anna.chat, "x").await;
    assert!(matches!(r, Err(Error::Locked)));
    assert!(matches!(a.t.older(&anna.chat).await, Err(Error::Locked)));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn suche_laedt_verlauf_nach_und_springt() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let anna = User::new(&ca, &front, "Anna").await;
    let bernd = User::new(&ca, &front, "Bernd").await;

    let mut create = CreateRoom::new();
    create.invite = vec![bernd.id.as_str().try_into().unwrap()];
    let room = anna.chat.client().unwrap().create_room(create).await;
    let room = room.unwrap();
    let id = room.room_id().to_string();
    for n in 0..260 {
        let c = RoomMessageEventContent::text_plain(format!("Notiz nr{n} zum Treffen"));
        room.send(c).await.unwrap();
    }
    bernd.room("Einladung", |r| r.invited).await;
    rooms::join(&bernd.chat, &id).await.unwrap();
    bernd.room("Raum", |r| r.id == id && !r.invited).await;

    let (plan, rx) = tokio::sync::watch::channel(Plan {
        paused: true,
        ..Plan::default()
    });
    let progress: Arc<Mutex<Option<Progress>>> = Arc::default();
    let (c, p) = (bernd.chat.clone(), progress.clone());
    let task = tokio::spawn(async move {
        search::run(&c, rx, |x| *p.lock().unwrap() = Some(x)).await;
    });
    let state = |what: &'static str, f: fn(&Progress) -> bool| {
        let (q, p) = (progress.clone(), progress.clone());
        let get = move || (*q.lock().unwrap()).filter(f);
        async move { wait(what, get, || format!("{:?}", p.lock().unwrap())).await }
    };
    // Angehalten lädt nichts nach.
    state("Stand", |p| !p.complete).await;
    let find = async |text: &str, sender: Option<&str>| {
        search::find(&bernd.chat, text, Range::All, None, sender)
            .await
            .unwrap()
    };
    assert_eq!(find("nr3", None).await.len(), 0);

    plan.send_modify(|p| p.paused = false);
    let p = state("Verlauf", |p| p.complete).await;
    assert!(!p.full && p.used > 0 && p.unreadable == 0, "{p:?}");
    let mut hits = Vec::new();
    for _ in 0..100 {
        hits = find("treffen nr3", None).await;
        if hits.len() == 11 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(hits.len(), 11);
    let hit = hits.last().unwrap();
    assert_eq!((hit.sender.name.as_str(), &hit.room), ("Anna", &id));
    assert!(hit.parts.contains(&("nr3".into(), true)), "{hit:?}");
    assert_eq!(find("nr3", Some(&bernd.id)).await.len(), 0);

    // Sprung: die Umgebung der Fundstelle, danach weiter bis zum Ende.
    let v = bernd.at(&id, Some(&hit.event)).await;
    v.message("Fundstelle", |m| m.event.as_ref() == Some(&hit.event))
        .await;
    assert!(!v.messages().iter().any(|m| m.text.contains("nr259 ")));
    let mut end = false;
    for _ in 0..20 {
        end = v.t.newer(&bernd.chat).await.unwrap();
        if end {
            break;
        }
    }
    assert!(end);
    v.message("Ende", |m| m.text.contains("nr259 ")).await;
    let e = Timeline::open(&bernd.chat, &id, Some("$gibtesnicht")).await;
    assert!(matches!(e, Err(Error::Place)));

    // Gelöschtes verschwindet auch aus der Suche.
    room.redact(
        <&EventId>::try_from(hit.event.as_str()).unwrap(),
        None,
        None,
    )
    .await
    .unwrap();
    for _ in 0..100 {
        hits = find("treffen nr3", None).await;
        if hits.len() == 10 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(hits.len(), 10);
    bernd.vault.lock();
    let r = search::find(&bernd.chat, "nr3", Range::All, None, None).await;
    assert!(matches!(r, Err(Error::Locked)));
    task.abort();
}

/// Genau ein Raum mit einer Lücke, und der ist geöffnet.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn geoeffneter_raum_laedt_im_hintergrund() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let anna = User::new(&ca, &front, "Anna").await;
    let bernd = User::new(&ca, &front, "Bernd").await;
    let mut create = CreateRoom::new();
    create.invite = vec![bernd.id.as_str().try_into().unwrap()];
    let room = anna.chat.client().unwrap().create_room(create).await;
    let room = room.unwrap();
    let id = room.room_id().to_string();
    for n in 0..260 {
        let c = RoomMessageEventContent::text_plain(format!("Notiz nr{n} zum Treffen"));
        room.send(c).await.unwrap();
    }
    bernd.room("Einladung", |r| r.invited).await;
    rooms::join(&bernd.chat, &id).await.unwrap();
    bernd.room("Raum", |r| r.id == id && !r.invited).await;
    let v = bernd.open(&id).await;
    v.message("Ende", |m| m.text.contains("nr259 ")).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let shown = v.messages().len();

    let (plan, rx) = tokio::sync::watch::channel(Plan {
        paused: true,
        ..Plan::default()
    });
    let progress: Arc<Mutex<Option<Progress>>> = Arc::default();
    let (c, p) = (bernd.chat.clone(), progress.clone());
    let task = tokio::spawn(async move {
        search::run(&c, rx, |x| *p.lock().unwrap() = Some(x)).await;
    });
    let state = |f: fn(&Progress) -> bool| {
        let (q, p) = (progress.clone(), progress.clone());
        let get = move || (*q.lock().unwrap()).filter(f);
        async move { wait("Stand", get, || format!("{:?}", p.lock().unwrap())).await }
    };
    let old = state(|p| !p.complete && !p.over).await;
    plan.send_modify(|p| p.paused = false);
    state(|p| p.complete).await;
    // Alles ist durchsuchbar, die Anzeige aber nicht gewachsen.
    let find = async || {
        let hits = search::find(&bernd.chat, "treffen", Range::All, Some(&id), None).await;
        hits.unwrap().len()
    };
    for _ in 0..100 {
        if find().await == 100 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(find().await, 100);
    let first = search::find(&bernd.chat, "nr0", Range::All, Some(&id), None).await;
    assert_eq!(first.unwrap().len(), 1);
    let now = v.messages();
    assert_eq!(now.len(), shown);
    assert!(now.last().unwrap().text.contains("nr259 "));
    // Neues erscheint weiter sofort.
    let c = RoomMessageEventContent::text_plain("Notiz ganz neu");
    room.send(c).await.unwrap();
    v.message("Neu", |m| m.text.contains("ganz neu")).await;
    assert_eq!(v.messages().len(), shown + 1);

    // Hochscrollen zeigt es, jede Nachricht genau einmal und in Folge.
    let mut end = false;
    for _ in 0..30 {
        end = v.t.older(&bernd.chat).await.unwrap();
        if end {
            break;
        }
    }
    assert!(end);
    v.message("Anfang", |m| m.text.contains("nr0 ")).await;
    let texts: Vec<_> = v.messages().iter().map(|m| m.text.clone()).collect();
    let all = (0..260).map(|n| format!("Notiz nr{n} zum Treffen"));
    assert_eq!(
        texts,
        all.chain(["Notiz ganz neu".into()]).collect::<Vec<_>>()
    );

    // Der angezeigte Stand kann veraltet sein; gemessen wird frisch.
    assert!(search::used(&bernd.chat).await.unwrap() > old.used);
    bernd.vault.lock();
    let r = search::used(&bernd.chat).await;
    assert!(matches!(r, Err(Error::Locked)));
    task.abort();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn geraete_bestaetigen_und_wiederherstellen() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let one = User::new(&ca, &front, "Anna").await;
    one.device_is(Device::Confirmed).await;

    let room = one.chat.client().unwrap().create_room(CreateRoom::new());
    let room = room.await.unwrap();
    room.enable_encryption().await.unwrap();
    let id = room.room_id().to_string();
    one.room("Raum", |r| r.id == id && r.encrypted).await;
    let v = one.open(&id).await;
    v.t.send(&one.chat, "vor dem zweiten Gerät").await.unwrap();
    v.message("gesendet", |m| m.delivery == Delivery::Sent)
        .await;
    let key = trust::set_up_recovery(&one.chat).await.unwrap();
    let t = trust::trust(&one.chat).await.unwrap();
    assert_eq!(
        (t.recovery, t.backup, t.others),
        (Recovery::On, true, false)
    );

    // Zweites Gerät: unbestätigt, dann über den Vergleich mit dem ersten.
    let two = one.device(&ca, &front).await;
    two.device_is(Device::Unconfirmed).await;
    assert!(trust::trust(&two.chat).await.unwrap().others);
    let r = trust::new_recovery_key(&two.chat).await;
    assert!(matches!(r, Err(Error::Unconfirmed)));
    let b = two.ask(With::Own).await;
    let a = one.asked().await;
    assert!(a.c.own && a.c.incoming && !b.c.incoming);
    a.end(Stage::Asked).await;
    a.c.accept(&one.chat).await.unwrap();
    let emojis = b.emojis().await;
    assert_eq!((emojis.len(), &emojis), (7, &a.emojis().await));
    b.c.answer(&two.chat, true).await.unwrap();
    b.end(Stage::Matched).await;
    a.c.answer(&one.chat, true).await.unwrap();
    a.end(Stage::Done).await;
    b.end(Stage::Done).await;
    two.device_is(Device::Confirmed).await;
    let l = trust::devices(&one.chat).await.unwrap();
    assert_eq!(l.iter().filter(|d| d.confirmed).count(), 2, "{l:?}");
    assert!(l[0].this && !l[1].this);
    // Die Schlüssel der Sicherung kommen vom ersten Gerät.
    let v = two.open(&id).await;
    v.message("alte Nachricht", |m| m.text == "vor dem zweiten Gerät")
        .await;

    // Drittes Gerät: mit dem Wiederherstellungsschlüssel.
    let three = one.device(&ca, &front).await;
    three.device_is(Device::Unconfirmed).await;
    for bad in ["", "falsch", &key[..key.len() - 5]] {
        let r = trust::recover(&three.chat, bad).await;
        assert!(matches!(r, Err(Error::BadKey)), "{r:?}");
    }
    trust::recover(&three.chat, &key).await.unwrap();
    three.device_is(Device::Confirmed).await;
    three.room("Raum", |r| r.id == id).await;
    let v = three.open(&id).await;
    v.message("alte Nachricht", |m| m.text == "vor dem zweiten Gerät")
        .await;

    // Ein neuer Schlüssel ersetzt den alten.
    let new = trust::new_recovery_key(&three.chat).await.unwrap();
    assert!(*new != *key);
    let four = one.device(&ca, &front).await;
    let r = trust::recover(&four.chat, &key).await;
    assert!(matches!(r, Err(Error::BadKey)), "{r:?}");
}

/// Ein neues Gerät lädt den Verlauf, bevor es bestätigt ist. Danach muss alles
/// lesbar werden, auch was gerade nicht im geöffneten Raum steht.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn bestaetigen_macht_den_geladenen_verlauf_lesbar() {
    const COUNT: usize = 150;
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let one = User::new(&ca, &front, "Anna").await;
    one.device_is(Device::Confirmed).await;
    let client = one.chat.client().unwrap();
    let room = client.create_room(CreateRoom::new()).await.unwrap();
    room.enable_encryption().await.unwrap();
    let id = room.room_id().to_string();
    one.room("Raum", |r| r.id == id && r.encrypted).await;
    let key = trust::set_up_recovery(&one.chat).await.unwrap();
    for n in 0..COUNT {
        // Mehrere Schlüssel, wie in einem alten Raum.
        if n % 30 == 0 {
            room.discard_room_key().await.unwrap();
        }
        let c = RoomMessageEventContent::text_plain(format!("Notiz nr{n} zum Treffen"));
        room.send(c).await.unwrap();
    }
    let backups = client.encryption().backups();
    backups.wait_for_steady_state().await.unwrap();

    let two = one.device(&ca, &front).await;
    two.device_is(Device::Unconfirmed).await;
    two.room("Raum", |r| r.id == id).await;
    let (_plan, rx) = tokio::sync::watch::channel(Plan::default());
    let progress: Arc<Mutex<Option<Progress>>> = Arc::default();
    let (c, p) = (two.chat.clone(), progress.clone());
    let task = tokio::spawn(async move {
        search::run(&c, rx, |x| *p.lock().unwrap() = Some(x)).await;
    });
    let state = |what: &'static str, f: fn(&Progress) -> bool| {
        let (q, p) = (progress.clone(), progress.clone());
        let get = move || (*q.lock().unwrap()).filter(f);
        async move { wait(what, get, || format!("{:?}", p.lock().unwrap())).await }
    };
    state("Verlauf", |p| p.complete && p.unreadable > 0).await;
    let v = two.open(&id).await;
    v.message("Nicht lesbar", |m| m.text.starts_with("Nicht lesbar"))
        .await;

    // Der Raum ist zu, wenn das Gerät bestätigt wird.
    v.task.abort();
    drop(v);
    two.chat.idle();
    tokio::time::sleep(Duration::from_secs(1)).await;

    trust::recover(&two.chat, &key).await.unwrap();
    // Auch was in keinem Raum zu sehen ist, wird lesbar.
    let until = Instant::now() + Duration::from_secs(45);
    loop {
        let l = search::find(&two.chat, "nr3", Range::All, None, None).await;
        let l = l.unwrap();
        if l.len() == 11 {
            break;
        }
        assert!(Instant::now() < until, "nur {} Treffer", l.len());
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let v = two.open(&id).await;
    let last = format!("Notiz nr{} zum Treffen", COUNT - 1);
    v.message("neueste Nachricht", |m| m.text == last).await;
    for _ in 0..30 {
        if v.t.older(&two.chat).await.unwrap() {
            break;
        }
    }
    let read = || {
        let l = v.messages();
        let n = l.iter().filter(|m| m.text.starts_with("Notiz nr")).count();
        (n == COUNT).then_some(())
    };
    wait("alle lesbar", read, || {
        let l = v.messages();
        let bad = l.iter().filter(|m| m.text.starts_with("Nicht lesbar"));
        format!("{} von {} nicht lesbar", bad.count(), l.len())
    })
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn personen_bestaetigen_und_neue_identitaet() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let anna = User::new(&ca, &front, "Anna").await;
    let bernd = User::new(&ca, &front, "Bernd").await;
    let room = rooms::direct(&anna.chat, &bernd.id).await.unwrap();
    let id = room.room_id().to_string();
    bernd.room("Einladung", |r| r.invited).await;
    rooms::join(&bernd.chat, &id).await.unwrap();
    bernd.room("Raum", |r| !r.invited && r.encrypted).await;
    let a = anna.open(&id).await;
    let b = bernd.open(&id).await;
    a.t.send(&anna.chat, "Hallo").await.unwrap();
    b.message("Nachricht", |m| m.text == "Hallo").await;
    let known = async || trust::known(&anna.chat, &bernd.id).await.unwrap();
    assert_eq!(known().await, Known::Seen);

    // Andere Symbole: beide Seiten brechen ab, niemand ist bestätigt.
    let x = anna.ask(With::Person(&bernd.id)).await;
    let y = bernd.asked().await;
    assert!(!y.c.own);
    assert_eq!(y.c.who.name, "Anna");
    y.c.accept(&bernd.chat).await.unwrap();
    x.emojis().await;
    y.emojis().await;
    y.c.answer(&bernd.chat, false).await.unwrap();
    x.end(Stage::Cancelled(Cancelled::Mismatch)).await;
    y.end(Stage::Cancelled(Cancelled::Mismatch)).await;
    assert_eq!(known().await, Known::Seen);

    // Abbruch durch die andere Seite.
    let x = anna.ask(With::Person(&bernd.id)).await;
    bernd.asked().await.c.cancel(&bernd.chat).await;
    x.end(Stage::Cancelled(Cancelled::There)).await;

    let x = anna.ask(With::Person(&bernd.id)).await;
    let y = bernd.asked().await;
    y.c.accept(&bernd.chat).await.unwrap();
    assert_eq!(x.emojis().await, y.emojis().await);
    x.c.answer(&anna.chat, true).await.unwrap();
    y.c.answer(&bernd.chat, true).await.unwrap();
    x.end(Stage::Done).await;
    y.end(Stage::Done).await;
    assert_eq!(known().await, Known::Confirmed);

    // Bernd setzt seine Identität zurück: Anna wird gewarnt, Senden hält an.
    let warned: Arc<Mutex<Vec<(String, Known)>>> = Arc::default();
    let (c, w, r) = (anna.chat.clone(), warned.clone(), id.clone());
    let task = tokio::spawn(async move {
        trust::changed(&c, &r, |l| {
            *w.lock().unwrap() = l.into_iter().map(|(p, k)| (p.id, k)).collect();
        })
        .await;
    });
    let Reset::Password(h) = trust::reset(&bernd.chat).await.unwrap() else {
        panic!("Synapse verlangt das Passwort");
    };
    let r = trust::finish_reset(&bernd.chat, &h, Some("falsch")).await;
    assert!(matches!(r, Err(Error::BadLogin)), "{r:?}");
    trust::finish_reset(&bernd.chat, &h, Some(&bernd.password))
        .await
        .unwrap();
    bernd.device_is(Device::Confirmed).await;
    let broken = || (*warned.lock().unwrap() == [(bernd.id.clone(), Known::Broken)]).then_some(());
    wait("Warnung", broken, || {
        format!("{:?}", warned.lock().unwrap())
    })
    .await;
    assert_eq!(known().await, Known::Broken);
    a.t.send(&anna.chat, "angehalten").await.unwrap();
    a.message("angehalten", |m| {
        m.text == "angehalten" && m.delivery == Delivery::Failed
    })
    .await;

    trust::accept_change(&anna.chat, &bernd.id).await.unwrap();
    let none = || warned.lock().unwrap().is_empty().then_some(());
    wait("Entwarnung", none, String::new).await;
    assert_eq!(known().await, Known::Seen);
    let m = a.message("angehalten", |m| m.text == "angehalten").await;
    a.t.retry(&anna.chat, &m.key).await.unwrap();
    b.message("danach", |m| m.text == "angehalten").await;
    task.abort();
}

/// Während die Bestätigung auf das Netz wartet, sperrt der Tresor. Danach geht
/// kein weiterer Schritt hinaus, auch wenn das Netz wieder antwortet.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn sperre_beendet_einen_laufenden_vergleich() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let one = User::new(&ca, &front, "Anna").await;
    one.device_is(Device::Confirmed).await;
    let (hold, held) = tokio::sync::watch::channel(false);
    let slow = slow_front(&ca, held).await;
    let two = one.device(&ca, &slow).await;
    two.device_is(Device::Unconfirmed).await;
    let a = one.ask(With::Own).await;
    let b = two.asked().await;
    b.c.accept(&two.chat).await.unwrap();
    assert_eq!(a.emojis().await, b.emojis().await);
    // Anna ist fertig; auf dem zweiten Gerät fehlen Prüfsumme und Abschluss.
    a.c.answer(&one.chat, true).await.unwrap();
    a.end(Stage::Matched).await;
    tokio::time::sleep(Duration::from_secs(1)).await;

    hold.send(true).unwrap();
    let (c, chat) = (b.c.clone(), two.chat.clone());
    let step = tokio::spawn(async move { c.answer(&chat, true).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!step.is_finished());
    two.vault.lock();
    let r = tokio::time::timeout(Duration::from_secs(1), step).await;
    assert!(matches!(r.unwrap().unwrap(), Err(Error::Locked)));
    hold.send(false).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    // Der Abschluss kam nie an.
    assert!(!a.stages.lock().unwrap().contains(&Stage::Done));
    let r = b.c.accept(&two.chat).await;
    assert!(matches!(r, Err(Error::Locked)));
    let l = trust::devices(&one.chat).await.unwrap();
    assert!(l.iter().any(|d| d.this && d.confirmed), "{l:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn sperre_beendet_das_annehmen_eines_vergleichs() {
    let ca = TestCa::new("Test-CA");
    let (_up, always) = tokio::sync::watch::channel(true);
    let front = tls_front(&ca, always).await;
    let one = User::new(&ca, &front, "Anna").await;
    one.device_is(Device::Confirmed).await;
    let (hold, held) = tokio::sync::watch::channel(false);
    let slow = slow_front(&ca, held).await;
    let two = one.device(&ca, &slow).await;
    two.device_is(Device::Unconfirmed).await;
    let a = one.ask(With::Own).await;
    let b = two.asked().await;

    hold.send(true).unwrap();
    let (c, chat) = (b.c.clone(), two.chat.clone());
    let step = tokio::spawn(async move { c.accept(&chat).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!step.is_finished());
    two.vault.lock();
    let r = tokio::time::timeout(Duration::from_secs(1), step).await;
    assert!(matches!(r.unwrap().unwrap(), Err(Error::Locked)));
    hold.send(false).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    // Der Schlüssel des zweiten Geräts kam nie an, also auch keine Symbole.
    let l = a.stages.lock().unwrap();
    assert!(!l.iter().any(|s| matches!(s, Stage::Compare(_))), "{l:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn sperre_beendet_laufende_aenderungen() {
    let ca = TestCa::new("Test-CA");
    let (hold, held) = tokio::sync::watch::channel(false);
    let slow = slow_front(&ca, held).await;
    let u = User::new(&ca, &slow, "Anna").await;
    u.device_is(Device::Confirmed).await;
    let new = |name: &str| manage::New {
        name: name.into(),
        topic: String::new(),
        invite: Vec::new(),
        public: false,
        encrypted: true,
        space: false,
    };
    let id = manage::create(&u.chat, &new("Eins")).await.unwrap();
    u.room("Raum", |r| r.id == id).await;

    // Auf dem eigenen Server: Der Test fragt keinen fremden.
    let person = u.id.replacen('@', "@niemand-", 1);
    hold.send(true).unwrap();
    let (c, id2, other) = (u.chat.clone(), id.clone(), new("Zwei"));
    let steps = tokio::spawn(async move {
        tokio::join!(
            manage::create(&c, &other),
            manage::set_name(&c, &id2, "Neu"),
            manage::invite(&c, &id2, &person),
            manage::set_mode(&c, &id2, manage::Mode::Mute),
            rooms::block(&c, &person, true),
            manage::leave(&c, &id2),
        )
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!steps.is_finished());
    u.vault.lock();
    // Auch ohne Antwort des Servers endet alles sofort.
    let r = tokio::time::timeout(Duration::from_secs(1), steps).await;
    let (create, name, invite, mode, block, leave) = r.unwrap().unwrap();
    assert!(matches!(create, Err(Error::Locked)), "{create:?}");
    for r in [name, invite, mode, block, leave] {
        assert!(matches!(r, Err(Error::Locked)), "{r:?}");
    }
}

/// Anna und Bernd in einem verschlüsselten Direktchat.
async fn pair() -> (User, User, String) {
    let ca = TestCa::new("Test-CA");
    // Offen, solange der Test läuft.
    let (up, up_rx) = tokio::sync::watch::channel(true);
    std::mem::forget(up);
    let url = tls_front(&ca, up_rx).await;
    let anna = User::new(&ca, &url, "Anna").await;
    let bernd = User::new(&ca, &url, "Bernd").await;
    let mut create = CreateRoom::new();
    create.invite = vec![bernd.id.as_str().try_into().unwrap()];
    create.is_direct = true;
    let client = anna.chat.client().unwrap();
    let room = client.create_room(create).await.unwrap();
    room.enable_encryption().await.unwrap();
    let id = room.room_id().to_string();
    bernd.room("Einladung", |r| r.invited).await;
    rooms::join(&bernd.chat, &id).await.unwrap();
    bernd.room("Raum", |r| !r.invited && r.encrypted).await;
    (anna, bernd, id)
}

async fn joined(v: &View) {
    let joined = |i: &Item| matches!(i, Item::Info { text, .. } if text.contains("beigetreten"));
    let find = || v.items.lock().unwrap().iter().any(joined).then_some(());
    wait("Beitritt", find, String::new).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen Homeserver"]
async fn dateien_senden_laden_und_weiterleiten() {
    let (anna, bernd, id) = pair().await;
    let (a, b) = (anna.open(&id).await, bernd.open(&id).await);
    joined(&a).await;

    let file = |name: &str, mime: &str, data: &[u8], picture| Outgoing {
        name: name.into(),
        mime: mime.into(),
        data: data.to_vec().into(),
        picture,
    };
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\ngrosses Bild";
    let picture = Picture {
        width: 4000,
        height: 3000,
        preview: Some((b"kleines Bild".to_vec(), 800, 600)),
    };
    let list = vec![
        file("Foto.png", "image/png", PNG, Some(picture)),
        file("Plan.pdf", "application/pdf", b"%PDF-Inhalt", None),
        // Nicht lesbar: geht als Datei hinaus, nicht als Bild.
        file("kaputt.png", "image/png", b"kein Bild", None),
    ];
    a.t.send_files(&anna.chat, list, "Vom **Ausflug**", None)
        .await
        .unwrap();

    let named = |v: &View, name: &str| {
        v.messages()
            .into_iter()
            .find(|m| m.event.is_some() && m.file.as_ref().is_some_and(|f| f.name == name))
    };
    let get = async |v: &View, name: &str| {
        wait(name, || named(v, name), || format!("{:#?}", v.messages())).await
    };
    let foto = get(&b, "Foto.png").await;
    let f = foto.file.clone().unwrap();
    assert_eq!((f.kind, f.size), (Kind::Image, Some(PNG.len() as u64)));
    assert_eq!((f.width, f.height), (Some(4000), Some(3000)));
    assert_eq!(foto.text, "Vom **Ausflug**");
    assert!(foto.content.is_some(), "Unterschrift ist formatiert");
    assert_eq!(foto.warning, None);
    let (_, data) = b.t.file(&bernd.chat, &foto.key).await.unwrap();
    assert_eq!(&data[..], PNG);
    let small = b.t.preview(&bernd.chat, &foto.key).await.unwrap();
    assert_eq!(&small[..], b"kleines Bild");
    let plan = get(&b, "Plan.pdf").await;
    assert_eq!(plan.file.unwrap().kind, Kind::Pdf);
    assert_eq!(plan.text, "");
    let odd = get(&b, "kaputt.png").await;
    assert_eq!(odd.file.unwrap().kind, Kind::Other);

    // Fremde Apps nennen Falsches: Es zählt nur der Inhalt.
    let client = anna.chat.client().unwrap();
    let room = client.get_room(id.as_str().try_into().unwrap()).unwrap();
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0 kein ganzes Foto, aber der Anfang";
    for (name, mime, data, kind) in [
        ("Rechnung.pdf", "application/pdf", JPEG, Kind::Image),
        ("Notiz.txt", "text/plain", b"%PDF-1.7 Inhalt", Kind::Pdf),
        ("Falsch.pdf", "application/pdf", b"MZ Programm", Kind::Other),
    ] {
        let config = Default::default();
        room.send_attachment(name, &mime.parse().unwrap(), data.to_vec(), config)
            .await
            .unwrap();
        let m = get(&b, name).await;
        // Zweimal: vom Server und gemerkt.
        for _ in 0..2 {
            let k = b.t.kind(&bernd.chat, &m.key).await.unwrap();
            assert_eq!(k, kind, "{name}");
        }
        assert_eq!(&b.t.view(&bernd.chat, &m.key).await.unwrap()[..], data);
    }
    // Als Bild Geschicktes behält seine Art; anzeigen lässt sich nur Lesbares.
    let k = b.t.kind(&bernd.chat, &foto.key).await.unwrap();
    assert_eq!(k, Kind::Image);

    // Weiterleiten: dieselbe Datei in einem anderen Raum, ohne Absender.
    let mut create = CreateRoom::new();
    create.name = Some("Ablage".into());
    let client = bernd.chat.client().unwrap();
    let other = client.create_room(create).await.unwrap();
    other.enable_encryption().await.unwrap();
    let to = other.room_id().to_string();
    bernd.room("Ablage", |r| r.id == to && r.encrypted).await;
    b.t.forward(&bernd.chat, &foto.key, &other).await.unwrap();
    let c = bernd.open(&to).await;
    let copy = get(&c, "Foto.png").await;
    let (_, data) = c.t.file(&bernd.chat, &copy.key).await.unwrap();
    assert_eq!(&data[..], PNG);

    // Eine Textnachricht hat keine Datei.
    a.t.send(&anna.chat, "nur Text").await.unwrap();
    let m = b.message("Text", |m| m.text == "nur Text").await;
    let r = b.t.file(&bernd.chat, &m.key).await;
    assert!(matches!(r, Err(Error::NoMessage)));

    // Nach dem Sperren kommt nichts mehr heraus.
    bernd.vault.lock();
    assert!(b.t.file(&bernd.chat, &foto.key).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen Homeserver"]
async fn antworten_reagieren_bearbeiten_loeschen_tippen() {
    let (anna, bernd, id) = pair().await;
    let (a, b) = (anna.open(&id).await, bernd.open(&id).await);
    joined(&a).await;
    a.t.send(&anna.chat, "Kommst du?").await.unwrap();
    let m = b.message("Frage", |m| m.text == "Kommst du?").await;

    // Antwort mit Zitat. Bernd erwähnt damit Anna.
    let to = m.event.clone().unwrap();
    b.t.reply(&bernd.chat, &to, "Ja, **gern**").await.unwrap();
    let r = a.message("Antwort", |m| m.reply.is_some() && !m.own).await;
    let q = r.reply.unwrap();
    assert_eq!(q.event, to);
    assert_eq!(q.name.as_deref(), Some("Anna"));
    assert_eq!(q.text.as_deref(), Some("Kommst du?"));
    assert_eq!(r.text, "Ja, **gern**");
    assert!(!r.editable, "Fremdes lässt sich nicht bearbeiten");
    let nowhere = b.t.reply(&bernd.chat, "kein Ereignis", "x").await;
    assert!(matches!(nowhere, Err(Error::NoMessage)));

    // Reaktion setzen, mitzählen, zurücknehmen.
    b.t.react(&bernd.chat, &m.key, "👍").await.unwrap();
    let has = |n: usize, own: bool| {
        move |m: &Message| match m.reactions.as_slice() {
            [r] => m.text == "Kommst du?" && r.key == "👍" && (r.count, r.own) == (n, own),
            _ => false,
        }
    };
    let mine = a.message("Reaktion", has(1, false)).await;
    assert_eq!(mine.reactions[0].people, [bernd.id.as_str()]);
    a.t.react(&anna.chat, &mine.key, "👍").await.unwrap();
    b.message("beide", has(2, true)).await;
    b.t.react(&bernd.chat, &m.key, "👍").await.unwrap();
    a.message("nur Anna", has(1, true)).await;
    let long = "x".repeat(500);
    let r = b.t.react(&bernd.chat, &m.key, &long).await;
    assert!(matches!(r, Err(Error::Change)));

    // Bearbeiten: nur eigene, nicht leer.
    assert!(mine.editable);
    let foreign = b.t.edit(&bernd.chat, &m.key, "gefälscht").await;
    assert!(matches!(foreign, Err(Error::Change)));
    let empty = a.t.edit(&anna.chat, &mine.key, "  ").await;
    assert!(matches!(empty, Err(Error::Change)));
    a.t.edit(&anna.chat, &mine.key, "Kommst du *morgen*?")
        .await
        .unwrap();
    let e = b.message("bearbeitet", |m| m.edited).await;
    assert_eq!(e.text, "Kommst du *morgen*?");
    assert!(e.content.is_some());

    // Tippanzeige: der andere sieht sie, ich selbst nicht.
    let (seen, own): (Arc<Mutex<Vec<String>>>, Arc<Mutex<usize>>) = Default::default();
    let see = |l: Vec<chatkern::timeline::Person>| {
        *seen.lock().unwrap() = l.into_iter().map(|p| p.name).collect();
    };
    let count = |_| *own.lock().unwrap() += 1;
    let look = async {
        a.t.typing(&anna.chat, true).await.unwrap();
        let now = |n: usize| (seen.lock().unwrap().len() == n).then_some(());
        wait("tippt", || now(1), String::new).await;
        assert_eq!(*seen.lock().unwrap(), ["Anna"]);
        a.t.typing(&anna.chat, false).await.unwrap();
        wait("fertig", || now(0), String::new).await;
    };
    tokio::select! {
        _ = b.t.writers(&bernd.chat, see) => unreachable!(),
        _ = a.t.writers(&anna.chat, count) => unreachable!(),
        _ = look => {}
    }
    assert_eq!(*own.lock().unwrap(), 0);

    // Löschen: nur eigene; der Text verschwindet bei allen.
    assert!(matches!(
        b.t.delete(&bernd.chat, &m.key).await,
        Err(Error::Change)
    ));
    a.t.delete(&anna.chat, &mine.key).await.unwrap();
    let gone = |m: &Message| m.text == "Nachricht gelöscht" && m.style == Style::Placeholder;
    let g = b.message("gelöscht", gone).await;
    assert!(g.reactions.is_empty() && !g.editable);
    let q = |m: &Message| {
        let q = m.reply.as_ref();
        q.is_some_and(|q| q.text.as_deref() != Some("Kommst du?"))
    };
    a.message("Zitat ohne Text", q).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen Homeserver"]
async fn raeume_anlegen_verwalten_und_finden() {
    let (anna, bernd, _) = pair().await;
    let word = format!("Werkstatt{}", &random()[..8]);
    let new = New {
        name: word.clone(),
        topic: "Alles rund ums Holz".into(),
        public: true,
        ..New::default()
    };
    let id = manage::create(&anna.chat, &new).await.unwrap();
    anna.room("neuer Raum", |r| r.id == id && !r.encrypted)
        .await;
    let nameless = manage::create(&anna.chat, &New::default()).await;
    assert!(matches!(nameless, Err(Error::NoName)));
    let odd = New {
        name: "x".into(),
        invite: vec!["Erika".into()],
        ..New::default()
    };
    let odd = manage::create(&anna.chat, &odd).await;
    assert!(matches!(odd, Err(Error::BadAddress)));
    // Dieses Gerät ist bestätigt, der Raum also von Anfang an verschlüsselt.
    let new = New {
        name: "Intern".into(),
        encrypted: true,
        invite: vec![bernd.id.clone()],
        ..New::default()
    };
    let inner = manage::create(&anna.chat, &new).await.unwrap();
    bernd
        .room("Einladung", |r| r.id == inner && r.invited)
        .await;
    let hidden = anna.room("Intern", |r| r.id == inner && r.encrypted).await;
    assert!(!hidden.muted);

    // Finden und beitreten.
    // Das Verzeichnis füllt der Server etwas später.
    let mut l = Vec::new();
    for _ in 0..100 {
        l = manage::find_public(&bernd.chat, &word, "").await.unwrap();
        if !l.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let [found] = l.as_slice() else {
        panic!("{l:?}")
    };
    assert_eq!((found.name.as_str(), found.members), (word.as_str(), 1));
    assert_eq!(found.joined, None);
    let bad = manage::find_public(&bernd.chat, "", "kein server").await;
    assert!(matches!(bad, Err(Error::BadServer)));
    let joined = manage::join(&bernd.chat, &found.address).await.unwrap();
    assert_eq!(joined, id);
    bernd
        .room("beigetreten", |r| r.id == id && !r.invited)
        .await;

    // Rechte: Anna darf alles, Bernd nichts davon.
    let look = async |u: &User| manage::details(&u.chat, &id).await.unwrap();
    let a = look(&anna).await;
    assert_eq!((a.topic.as_str(), a.public), ("Alles rund ums Holz", true));
    assert_eq!(a.count, 2);
    assert!(a.can.invite && a.can.name && a.can.topic && a.can.pin);
    let of = |d: &Details, u: &User| {
        let m = d.members.iter().find(|m| m.person.id == u.id);
        m.cloned().unwrap()
    };
    let b = of(&a, &bernd);
    assert!(b.role == Role::User && b.kick && b.ban && b.promote);
    let d = look(&bernd).await;
    assert!(!d.can.name && !d.can.pin);
    assert!(!of(&d, &anna).kick && !of(&d, &anna).promote);
    let r = manage::set_name(&bernd.chat, &id, "Meins").await;
    assert!(matches!(r, Err(Error::Manage)));
    manage::set_role(&anna.chat, &id, &bernd.id, Role::Moderator)
        .await
        .unwrap();
    manage::set_name(&anna.chat, &id, "Holzwerkstatt")
        .await
        .unwrap();
    manage::set_topic(&anna.chat, &id, "Neu").await.unwrap();
    bernd.room("Name", |r| r.name == "Holzwerkstatt").await;
    assert_eq!(of(&look(&anna).await, &bernd).role, Role::Moderator);

    // Mitteilungen: Die Liste zeigt stumme Räume.
    manage::set_mode(&bernd.chat, &id, Mode::Mute)
        .await
        .unwrap();
    assert_eq!(look(&bernd).await.mode, Mode::Mute);
    bernd.room("stumm", |r| r.id == id && r.muted).await;
    manage::set_mode(&bernd.chat, &id, Mode::Default)
        .await
        .unwrap();
    assert_eq!(look(&bernd).await.mode, Mode::Default);
    bernd
        .room("nicht mehr stumm", |r| r.id == id && !r.muted)
        .await;

    // Favoriten gehören nur dem eigenen Konto.
    for on in [true, false] {
        manage::set_favourite(&bernd.chat, &id, on).await.unwrap();
        let is = move |r: &Room| r.favourite == on;
        bernd.room("Favorit", |r| r.id == id && is(r)).await;
        assert!(!anna.room("Raum", |r| r.id == id).await.favourite);
    }
    manage::set_keyword(&bernd.chat, "Hobel", true)
        .await
        .unwrap();
    assert_eq!(manage::keywords(&bernd.chat).await.unwrap(), ["Hobel"]);
    manage::set_keyword(&bernd.chat, "Hobel", false)
        .await
        .unwrap();
    assert!(manage::keywords(&bernd.chat).await.unwrap().is_empty());

    // Anheften, Datum, fremde Nachricht löschen.
    let (va, vb) = (anna.open(&id).await, bernd.open(&id).await);
    va.t.send(&anna.chat, "Bitte aufräumen").await.unwrap();
    let there = |m: &Message| m.text == "Bitte aufräumen" && m.event.is_some();
    let m = vb.message("Nachricht", there).await;
    let event = m.event.clone().unwrap();
    manage::pin(&anna.chat, &id, &event, true).await.unwrap();
    let mut pinned = Vec::new();
    for _ in 0..50 {
        pinned = look(&bernd).await.pinned;
        if !pinned.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        (pinned[0].event.as_str(), pinned[0].text.as_str()),
        (event.as_str(), "Bitte aufräumen")
    );
    let at = manage::at_time(&bernd.chat, &id, m.time).await.unwrap();
    assert_eq!(at, event);
    let later = manage::at_time(&bernd.chat, &id, m.time + 86_400_000).await;
    assert!(later.is_ok(), "sonst die letzte davor");
    vb.t.delete(&bernd.chat, &m.key).await.unwrap();
    va.message("gelöscht", |m| m.text == "Nachricht gelöscht")
        .await;

    // Ausschließen und verlassen.
    manage::ban(&anna.chat, &id, &bernd.id, true).await.unwrap();
    bernd.gone(&id).await;
    let again = manage::join(&bernd.chat, &id).await;
    assert!(matches!(again, Err(Error::Join)));
    let out = of(&look(&anna).await, &bernd);
    assert!(out.banned && out.ban && !out.kick);
    manage::ban(&anna.chat, &id, &bernd.id, false)
        .await
        .unwrap();
    manage::invite(&anna.chat, &id, &bernd.id).await.unwrap();
    bernd.room("wieder da", |r| r.id == id && r.invited).await;
    manage::kick(&anna.chat, &id, &bernd.id).await.unwrap();
    bernd.gone(&id).await;
    manage::leave(&anna.chat, &id).await.unwrap();
    anna.gone(&id).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen Homeserver"]
async fn spaces_zeigen_ihre_raeume() {
    let (anna, bernd, inner) = pair().await;
    let new = |name: &str, space, invite: Vec<String>| New {
        name: name.into(),
        space,
        public: !space,
        invite,
        ..New::default()
    };
    let space = new("Verein", true, vec![bernd.id.clone()]);
    let space = manage::create(&anna.chat, &space).await.unwrap();
    let open = new("Garten", false, vec![]);
    let open = manage::create(&anna.chat, &open).await.unwrap();
    anna.room("Garten", |r| r.id == open).await;

    let shown: Arc<Mutex<Vec<Space>>> = Arc::default();
    let (c, s) = (anna.chat.clone(), shown.clone());
    let task = tokio::spawn(async move {
        spaces::watch(&c, |l| *s.lock().unwrap() = l.to_vec()).await;
    });
    let see = async |what: &str, f: &dyn Fn(&Space) -> bool| {
        let find = || shown.lock().unwrap().iter().find(|s| f(s)).cloned();
        wait(what, find, || format!("{:?}", shown.lock().unwrap())).await
    };
    let s = see("Space", &|s| s.id == space).await;
    assert!(s.edit && s.children.is_empty() && s.name == "Verein");
    for room in [&open, &inner] {
        spaces::put(&anna.chat, &space, room, true).await.unwrap();
    }
    let s = see("Räume", &|s| s.children.len() == 2).await;
    assert_eq!(s.children, [open.clone(), inner.clone()]);
    let own = spaces::put(&anna.chat, &space, &space, true).await;
    assert!(matches!(own, Err(Error::Manage)));

    // Die Einladung steht bei den Räumen, der Space danach nicht mehr.
    let i = bernd.room("Einladung", |r| r.id == space).await;
    assert!(i.invited && i.space);
    rooms::join(&bernd.chat, &space).await.unwrap();
    bernd.gone(&space).await;
    let mut l = Vec::new();
    for _ in 0..50 {
        l = spaces::children(&bernd.chat, &space).await.unwrap();
        if l.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let garden = l.iter().find(|c| c.id == open).expect("Garten");
    assert!(!garden.joined && !garden.space && garden.name == "Garten");
    assert!(l.iter().any(|c| c.id == inner && c.joined));
    let id = manage::join(&bernd.chat, &garden.address).await.unwrap();
    assert_eq!(id, open);
    let no = spaces::put(&bernd.chat, &space, &open, false).await;
    assert!(matches!(no, Err(Error::Manage)), "Bernd darf das nicht");

    spaces::put(&anna.chat, &space, &open, false).await.unwrap();
    see("entfernt", &|s| s.children == [inner.clone()]).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen Homeserver"]
async fn threads_stehen_im_raum_und_fuer_sich() {
    let (anna, bernd, id) = pair().await;
    let (a, b) = (anna.open(&id).await, bernd.open(&id).await);
    joined(&a).await;
    a.t.send(&anna.chat, "Wer kommt?").await.unwrap();
    let m = b.message("Frage", |m| m.text == "Wer kommt?" && m.event.is_some());
    let root = m.await.event.unwrap();
    let t = Timeline::thread(&bernd.chat, &id, &root).await.unwrap();
    let t = view(&bernd, t);
    t.t.send(&bernd.chat, "Ich").await.unwrap();
    t.message("im Thread", |m| m.text == "Ich" && m.event.is_some())
        .await;
    // Im Raum steht die Antwort mit ihrem Thread, ohne Zitat.
    let r = a.message("im Raum", |m| m.text == "Ich").await;
    assert_eq!(r.thread.as_deref(), Some(root.as_str()));
    assert_eq!(r.reply, None);
    let first = a.message("Zahl", |m| m.replies == Some(1)).await;
    assert_eq!(first.event.as_deref(), Some(root.as_str()));

    // Antwort mit Zitat bleibt im Thread, anderes aus dem Raum fehlt dort.
    let o = Timeline::thread(&anna.chat, &id, &root).await.unwrap();
    let o = view(&anna, o);
    let to = o.message("Thread", |m| m.text == "Ich").await;
    a.t.send(&anna.chat, "Anderes Thema").await.unwrap();
    let to = to.event.unwrap();
    o.t.reply(&anna.chat, &to, "Schön").await.unwrap();
    let r = t.message("Antwort", |m| m.text == "Schön").await;
    assert_eq!(r.reply.unwrap().event, to);
    // Den Anfang lädt der Thread nach.
    while !t.t.older(&bernd.chat).await.unwrap() {}
    t.message("Anfang", |m| m.text == "Wer kommt?").await;
    let texts: Vec<_> = t.messages().into_iter().map(|m| m.text).collect();
    assert_eq!(texts, ["Wer kommt?", "Ich", "Schön"]);
    let bad = Timeline::thread(&anna.chat, &id, "nichts").await;
    assert!(matches!(bad, Err(Error::Place)));
}
