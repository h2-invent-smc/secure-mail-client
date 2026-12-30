//! Verbindung zum Homeserver und Bindung an die Sperre des Tresors.

use std::sync::Arc;

use chatkern::search::Limit;
use chatkern::{Chat, Error};
use chatkern::{Net, Proxy};
use testserver::TestCa;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tresor::{KdfParams, Vault};
use url::Url;

fn random() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn vault() -> (tempfile::TempDir, Arc<Vault>, String) {
    let dir = tempfile::tempdir().unwrap();
    let pw = random();
    let v = Vault::create(&dir.path().join("t"), &pw, KdfParams::MINIMUM).unwrap();
    (dir, Arc::new(v), pw)
}

/// Vertraut nur der Test-CA.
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

/// HTTPS-Server, der auf jede Anfrage `reply` antwortet.
async fn server(ca: &TestCa, names: &[&str], reply: String) -> Url {
    let acceptor = TlsAcceptor::from(ca.server_config(names));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, reply) = (acceptor.clone(), reply.clone());
            tokio::spawn(async move {
                let Ok(mut s) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut buf = vec![0; 8192];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(reply.as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });
    Url::parse(&format!("https://localhost:{port}")).unwrap()
}

fn json(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn versions() -> String {
    json(r#"{"versions":["v1.11"]}"#)
}

#[tokio::test(flavor = "multi_thread")]
async fn verbindet_nur_mit_gueltigem_zertifikat() {
    let (_d, v, _) = vault();
    let ca = TestCa::new("Test-CA");
    let ok = server(&ca, &["localhost"], versions()).await;
    let chat = Chat::open(v.clone(), &ok, tls(&ca), Limit::None)
        .await
        .unwrap();
    chat.probe().await.unwrap();

    // Fremde CA und falscher Name.
    let foreign = server(&TestCa::new("Fremd"), &["localhost"], versions()).await;
    let name = server(&ca, &["matrix.example.org"], versions()).await;
    for url in [foreign, name] {
        let chat = Chat::open(v.clone(), &url, tls(&ca), Limit::None)
            .await
            .unwrap();
        assert!(
            matches!(chat.probe().await, Err(Error::Certificate)),
            "{url}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn weiterleitung_und_klartext_werden_nicht_befolgt() {
    let (_d, v, _) = vault();
    let ca = TestCa::new("Test-CA");
    let target = server(&ca, &["localhost"], versions()).await;
    let redirect = server(
        &ca,
        &["localhost"],
        format!("HTTP/1.1 302 Found\r\nLocation: {target}_matrix/client/versions\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    )
    .await;
    let chat = Chat::open(v.clone(), &redirect, tls(&ca), Limit::None)
        .await
        .unwrap();
    assert!(matches!(chat.probe().await, Err(Error::Connect)));

    let plain = Url::parse("http://localhost:1").unwrap();
    let r = Chat::open(v, &plain, tls(&ca), Limit::None).await;
    assert!(matches!(r, Err(Error::InvalidServer)));
}

#[tokio::test(flavor = "multi_thread")]
async fn sperre_beendet_die_verbindung_endgueltig() {
    let (_d, v, pw) = vault();
    let ca = TestCa::new("Test-CA");
    let url = server(&ca, &["localhost"], versions()).await;
    let chat = Chat::open(v.clone(), &url, tls(&ca), Limit::None)
        .await
        .unwrap();
    v.lock();
    assert!(matches!(chat.probe().await, Err(Error::Locked)));
    assert!(chat.client().is_err());
    let r = Chat::open(v.clone(), &url, tls(&ca), Limit::None).await;
    assert!(matches!(r, Err(Error::Locked)));

    // Nach dem Entsperren gilt die alte Verbindung weiter als beendet.
    v.unlock(&pw).unwrap();
    assert!(matches!(chat.probe().await, Err(Error::Locked)));
    chat.close();
    let chat = Chat::open(v, &url, tls(&ca), Limit::None).await.unwrap();
    chat.probe().await.unwrap();
}

/// Proxy, der sich die Ziele merkt und alles an `to` durchreicht.
async fn proxy(to: u16) -> (Via, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut a, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = vec![0; 4096];
                let n = a.read(&mut buf).await.unwrap();
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                log.lock()
                    .unwrap()
                    .push(head.lines().next().unwrap().into());
                a.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                let mut b = TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
            });
        }
    });
    (Via(port), seen)
}

/// Port eines Proxys.
struct Via(u16);

impl Via {
    fn net(&self, ca: &TestCa) -> Net {
        let p = Proxy::all(format!("http://127.0.0.1:{}", self.0)).unwrap();
        Net {
            tls: tls(ca),
            proxy: Some(p),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mit_proxy_geht_nichts_direkt() {
    let (_dir, vault, _) = vault();
    let ca = TestCa::new("Test-CA");
    let name = "matrix.example.org";
    let real = server(&ca, &[name], versions()).await;
    let url = Url::parse(&format!("https://{name}")).unwrap();
    let (p, seen) = proxy(real.port().unwrap()).await;
    let chat = Chat::open(vault.clone(), &url, p.net(&ca), Limit::Two)
        .await
        .unwrap();
    chat.probe().await.unwrap();
    let to = format!("CONNECT {name}:443 HTTP/1.1");
    assert_eq!(*seen.lock().unwrap(), [to.as_str()]);
    // Auch die Suche nach dem Homeserver.
    let _ = chatkern::login::discover(name, p.net(&ca)).await;
    let l = seen.lock().unwrap().clone();
    assert!(l.len() > 1 && l.iter().all(|t| *t == to), "{l:?}");

    // Ist der Proxy weg, bleibt der erreichbare Server unerreicht.
    let gone = Via(1);
    let open = server(&ca, &["localhost"], versions()).await;
    let chat = Chat::open(vault, &open, gone.net(&ca), Limit::Two)
        .await
        .unwrap();
    assert!(matches!(chat.probe().await, Err(Error::Connect)));
}

/// TLS vor einem Homeserver, der nur Klartext auf 127.0.0.1 spricht.
async fn tls_front(ca: &TestCa, upstream: String) -> Url {
    let acceptor = TlsAcceptor::from(ca.server_config(&["localhost"]));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, upstream) = (acceptor.clone(), upstream.clone());
            tokio::spawn(async move {
                let Ok(mut a) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut b = TcpStream::connect(upstream).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
            });
        }
    });
    Url::parse(&format!("https://localhost:{port}")).unwrap()
}

/// Zwei Nutzer an einem echten Homeserver: verschlüsselt senden, empfangen,
/// sperren, entsperren, weiterlesen. Aufruf:
/// `SMC_MATRIX_TEST=127.0.0.1:8008 cargo test -p chatkern -- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht einen lokalen Matrix-Server (SMC_MATRIX_TEST)"]
async fn verschluesselt_ueber_einen_homeserver() {
    use matrix_sdk::config::SyncSettings;
    use matrix_sdk::ruma::api::client::account::register::v3::Request as Register;
    use matrix_sdk::ruma::api::client::room::create_room::v3::Request as CreateRoom;
    use matrix_sdk::ruma::api::client::uiaa::{AuthData, Dummy};
    use matrix_sdk::ruma::events::room::message::{
        MessageType, OriginalSyncRoomMessageEvent, RoomMessageEventContent,
    };
    use std::sync::Mutex;
    use std::time::Duration;

    const TEXT: &str = "Klartextprobe-4711";
    let ca = TestCa::new("Test-CA");
    let url = tls_front(&ca, std::env::var("SMC_MATRIX_TEST").unwrap()).await;
    let (_da, va, _) = vault();
    let (_db, vb, pw_b) = vault();
    let anna = Chat::open(va, &url, tls(&ca), Limit::None).await.unwrap();
    let bernd = Chat::open(vb.clone(), &url, tls(&ca), Limit::None)
        .await
        .unwrap();
    for (chat, name) in [(&anna, "anna"), (&bernd, "bernd")] {
        let client = chat.client().unwrap();
        let mut r = Register::new();
        r.username = Some(format!("{name}{}", &random()[..8]));
        r.password = Some(random());
        r.auth = Some(AuthData::Dummy(Dummy::new()));
        client.matrix_auth().register(r).await.unwrap();
        client
            .encryption()
            .wait_for_e2ee_initialization_tasks()
            .await;
    }
    let (a, b) = (anna.client().unwrap(), bernd.client().unwrap());
    // Beide Identitäten sind angelegt, sonst erhält niemand Schlüssel.
    for c in [a, b] {
        let status = c.encryption().cross_signing_status().await.unwrap();
        assert!(status.is_complete());
    }

    let mut create = CreateRoom::new();
    create.invite = vec![b.user_id().unwrap().to_owned()];
    create.is_direct = true;
    let room = a.create_room(create).await.unwrap();
    room.enable_encryption().await.unwrap();
    b.sync_once(SyncSettings::new()).await.unwrap();
    b.join_room_by_id(room.room_id()).await.unwrap();
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    b.add_event_handler(
        move |ev: OriginalSyncRoomMessageEvent,
              info: Option<matrix_sdk::deserialized_responses::EncryptionInfo>| {
            let sink = sink.clone();
            async move {
                if let MessageType::Text(t) = ev.content.msgtype {
                    sink.lock().unwrap().push((t.body, info.is_some()));
                }
            }
        },
    );
    b.sync_once(SyncSettings::new()).await.unwrap();
    a.sync_once(SyncSettings::new()).await.unwrap();
    room.send(RoomMessageEventContent::text_plain(TEXT))
        .await
        .unwrap();
    let short = || SyncSettings::new().timeout(Duration::from_secs(1));
    for _ in 0..3 {
        b.sync_once(short()).await.unwrap();
    }
    assert_eq!(*got.lock().unwrap(), [(TEXT.to_owned(), true)]);

    // Kein Klartext in den Dateien des Tresors, auch nicht im WAL.
    let token = b.access_token().unwrap();
    for f in std::fs::read_dir(vb.dir()).unwrap() {
        let p = f.unwrap().path();
        if let Ok(data) = std::fs::read(&p) {
            for probe in [TEXT, &token, room.room_id().as_str()] {
                let hit = data.windows(probe.len()).any(|w| w == probe.as_bytes());
                assert!(!hit, "{p:?}");
            }
        }
    }

    // Sperren, entsperren: Sitzung und Raumschlüssel sind wieder da.
    let session = b.matrix_auth().session().unwrap();
    vb.lock();
    // Eine Nachricht, die gesperrt eintrifft, wird nicht verarbeitet und geht
    // nicht verloren.
    room.send(RoomMessageEventContent::text_plain("zweite"))
        .await
        .unwrap();
    let before = got.lock().unwrap().len();
    assert!(b.sync_once(short()).await.is_err());
    assert_eq!(got.lock().unwrap().len(), before);
    bernd.close();
    vb.unlock(&pw_b).unwrap();
    let bernd = Chat::open(vb.clone(), &url, tls(&ca), Limit::None)
        .await
        .unwrap();
    let b = bernd.client().unwrap();
    b.matrix_auth()
        .restore_session(session, matrix_sdk::store::RoomLoadSettings::default())
        .await
        .unwrap();
    assert!(b.get_room(room.room_id()).is_some());
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    b.add_event_handler(move |ev: OriginalSyncRoomMessageEvent| {
        let sink = sink.clone();
        async move { sink.lock().unwrap().push(ev.content.body().to_owned()) }
    });
    for _ in 0..3 {
        b.sync_once(short()).await.unwrap();
    }
    assert_eq!(*got.lock().unwrap(), ["zweite"]);

    // Fernlöschung bzw. Abmelden: nichts bleibt im Tresor.
    drop(bernd);
    vb.lock();
    vb.unlock(&pw_b).unwrap();
    assert!(!chatkern::is_empty(&vb).unwrap());
    chatkern::clear(&vb).unwrap();
    assert!(chatkern::is_empty(&vb).unwrap());
}
