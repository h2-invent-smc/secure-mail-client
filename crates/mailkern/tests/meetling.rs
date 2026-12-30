//! Meetling-Konferenzen (Outlook-Plugin-API von Jitsi-Admin) gegen einen
//! nachgestellten Server. Nur synthetische Daten; Token je Lauf erzeugt.
//! Die Relay-Einstellung ist prozessweit: Netztests laufen nacheinander.

use std::sync::Arc;

use mailkern::Error;
use mailkern::meetling::{self, Client};
use mailkern::relay::{self, Mode, RelayConfig, Url};
use mailkern::tls::Trust;
use testserver::http::{HttpServer, Reply};
use testserver::relay::{Config as RelayCfg, RelayServer};
use testserver::{HOST, TestCa, random_secret};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

static SERIELL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const JSON: &str = "application/json";
const API: &str = "/meetling/api/v1/outlook/plugin";

fn base() -> Url {
    meetling::parse_base("https://meet.example.org/meetling").unwrap()
}

#[test]
fn adresse_der_installation() {
    for (ein, aus) in [
        ("meet.example.org", "https://meet.example.org/"),
        (" https://MEET.example.org ", "https://meet.example.org/"),
        (
            "https://meet.example.org/meetling//",
            "https://meet.example.org/meetling/",
        ),
        (
            "https://meet.example.org:8443",
            "https://meet.example.org:8443/",
        ),
    ] {
        assert_eq!(meetling::parse_base(ein).unwrap().as_str(), aus);
    }
    for bad in [
        "",
        "http://meet.example.org",
        "https://u:p@meet.example.org",
        "https://meet.example.org/?a=1",
        "https://meet.example.org/#x",
        "javascript://x",
        "file:///etc/passwd",
    ] {
        assert!(meetling::parse_base(bad).is_err(), "{bad}");
    }
    assert_eq!(
        meetling::login_url(&base()).unwrap().as_str(),
        "https://meet.example.org/meetling/room/outlook/plugin/outlooklogin"
    );
}

/// Ein Token kommt nur vom exakten Endpunkt; das Fenster lädt nur HTTPS.
#[test]
fn anmeldefenster_nur_https_und_exakter_endpunkt() {
    let b = base();
    let u = |s: &str| Url::parse(s).unwrap();
    let ziel = "meet.example.org/meetling/room/outlook/plugin/outlooklogin";
    assert!(meetling::is_login_url(&b, &u(&format!("https://{ziel}"))));
    for bad in [
        format!("http://{ziel}"),
        format!("https://{ziel}?x=1"),
        format!("https://{ziel}#x"),
        format!("https://{ziel}/"),
        format!("https://a:b@{ziel}"),
        "https://boese.example.com/meetling/room/outlook/plugin/outlooklogin".into(),
        "https://meet.example.org/room/outlook/plugin/outlooklogin".into(),
    ] {
        assert!(!meetling::is_login_url(&b, &u(&bad)), "{bad}");
    }
    for ok in ["https://sso.example.com/auth?code=1", "about:blank"] {
        assert!(meetling::may_navigate(&u(ok)), "{ok}");
    }
    for bad in [
        "http://sso.example.com/",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,x",
        "https://a:b@sso.example.com/",
        "about:srcdoc",
    ] {
        assert!(!meetling::may_navigate(&u(bad)), "{bad}");
    }
    assert!(meetling::returns_via_http(
        &b,
        &u(&format!("http://{ziel}"))
    ));
    for bad in [
        format!("http://{ziel}?code=1"),
        "http://boese.example.com/meetling/room/outlook/plugin/outlooklogin".into(),
        "http://meet.example.org:8080/meetling/room/outlook/plugin/outlooklogin".into(),
        "http://meet.example.org/andere".into(),
        format!("https://{ziel}"),
    ] {
        assert!(!meetling::returns_via_http(&b, &u(&bad)), "{bad}");
    }
}

#[test]
fn anmeldeantwort() {
    let l =
        meetling::parse_login("\n{\"token\":\"abc123\",\"name\":\"Erika Musterfrau\"} ").unwrap();
    assert_eq!(
        (l.token.as_str(), l.name.as_str()),
        ("abc123", "Erika Musterfrau")
    );
    assert!(matches!(
        meetling::parse_login(r#"{"error":true,"reason":"No user loged in"}"#),
        Err(Error::MeetlingAuth)
    ));
    for bad in [
        "",
        "<html>Anmeldung</html>",
        "[]",
        "{}",
        r#"{"token":null,"name":"a"}"#,
        r#"{"token":"","name":"a"}"#,
        r#"{"token":"a b","name":"a"}"#,
        r#"{"token":"a\r\nX: y","name":"a"}"#,
        r#"{"token":"a","token":"b","name":"a"}"#,
        r#"{"token":"a"}"#,
    ] {
        assert!(meetling::parse_login(bad).is_err(), "{bad}");
    }
}

#[test]
fn serverliste() {
    let s = meetling::parse_servers(
        br#"[{"id":10,"name":"Berlin"},{"id":9007199254740993,"name":"Berlin"}]"#,
    )
    .unwrap();
    assert_eq!(s[1].id, "9007199254740993");
    assert!(meetling::parse_servers(b"[]").unwrap().is_empty());
    for bad in [
        r#"{}"#,
        r#"[{}]"#,
        r#"[{"id":"10","name":"a"}]"#,
        r#"[{"id":1.5,"name":"a"}]"#,
        r#"[{"id":1,"name":""}]"#,
        r#"[{"id":1,"name":"a"},{"id":1,"name":"b"}]"#,
    ] {
        assert!(meetling::parse_servers(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn konferenz_text_wie_im_outlook_addin() {
    let c = meetling::parse_conference(
        &base(),
        br#"{"url":"https://meet.example.org/r/start/a%2Fb?x=1","title":"t","id":268,
            "phone":{"numbers":{"message":"x","numbers":{"DE":"04122/012345","CH":"0123"},
            "numbersEnabled":false},"dialIn":"001234"}}"#,
    )
    .unwrap();
    assert_eq!(c.url, "https://meet.example.org/r/start/a%2Fb?x=1");
    assert_eq!(c.location, "Meetling Konferenz");
    assert!(c.text.starts_with(
        "Meetling-Konferenz\nTeilnehmen: https://meet.example.org/r/start/a%2Fb?x=1\n"
    ));
    assert!(c.text.contains("DE: 04122/012345\n") && c.text.contains("CH: 0123\n"));
    assert!(c.text.contains("Einwahl-PIN: 001234\n"));
    assert!(c.text.ends_with(
        "(nur für Moderatoren):\nhttps://meet.example.org/meetling/room/dashboard?editConference_id=268"
    ));
    // Die Einladung enthält alles außer dem Bearbeitungslink.
    assert!(c.invite.ends_with("Einwahl-PIN: 001234") && c.text.starts_with(&c.invite));
    assert!(!c.invite.contains("editConference_id"));
}

/// Ungültige Zusatzangaben verwerfen nie die schon angelegte Konferenz und
/// bringen keine fremden Zeilen in den Termin.
#[test]
fn konferenz_zusatzangaben_geprueft() {
    for id in ["null", "0", "-1", "1.5", "\"\"", "\"1&x=1\"", "true", "{}"] {
        let c = meetling::parse_conference(
            &base(),
            format!(r#"{{"url":"https://meet.example.org/r","id":{id}}}"#).as_bytes(),
        )
        .unwrap();
        assert_eq!(c.edit_url, None, "{id}");
    }
    for phone in [
        "null",
        "[]",
        r#"{"numbers":[]}"#,
        r#"{"numbers":{"numbers":{"DE":null,"AT":" ","CH":"1\nhttps://boese.example.com"}},"dialIn":{}}"#,
    ] {
        let c = meetling::parse_conference(
            &base(),
            format!(r#"{{"url":"https://meet.example.org/r","phone":{phone}}}"#).as_bytes(),
        )
        .unwrap();
        assert_eq!(
            c.text,
            "Meetling-Konferenz\nTeilnehmen: https://meet.example.org/r"
        );
    }
    for url in [
        "javascript:alert(1)",
        "file:///x",
        "ftp://meet.example.org/r",
        "https://a:b@meet.example.org/r",
        "/relativ",
        "https://meet.example.org/r\\nBcc: x",
        "https://meet.example.org/r x",
    ] {
        assert!(
            meetling::parse_conference(&base(), format!(r#"{{"url":"{url}"}}"#).as_bytes())
                .is_err(),
            "{url}"
        );
    }
}

struct U {
    ca: TestCa,
    server: HttpServer,
    token: String,
}

impl U {
    async fn neu() -> U {
        let ca = TestCa::new("Test-CA Meetling");
        let server = HttpServer::start(ca.server_config(&[HOST])).await;
        U {
            ca,
            server,
            token: random_secret(),
        }
    }
    fn trust(&self) -> Trust {
        Trust::Roots(vec![self.ca.root()])
    }
    fn client(&self) -> Client {
        let base = meetling::parse_base(&format!("{}/meetling", self.server.base())).unwrap();
        Client::new(&self.trust(), base, Zeroizing::new(self.token.clone())).unwrap()
    }
}

#[tokio::test]
async fn ablauf_gegen_server() {
    let _g = SERIELL.lock().await;
    relay::set_mode(Mode::Direct);
    let u = U::neu().await;
    let c = u.client();
    u.server.route(
        "GET",
        &format!("{API}/server"),
        Reply::ok(JSON, r#"[{"id":10,"name":"Berlin"}]"#),
    );
    u.server.route(
        "POST",
        &format!("{API}/createConference"),
        Reply::ok(
            JSON,
            r#"{"url":"https://meet.example.org/r","title":"t","id":1}"#,
        ),
    );
    u.server.route(
        "GET",
        &format!("{API}/logout"),
        Reply::ok(JSON, r#"{"token":null}"#),
    );
    let s = c.servers().await.unwrap();
    assert_eq!(s[0].name, "Berlin");
    c.create(&s[0].id).await.unwrap();
    c.logout().await.unwrap();

    let log = u.server.requests();
    assert_eq!(log.len(), 3);
    for r in &log {
        assert_eq!(
            r.header("authorization"),
            Some(format!("Bearer {}", u.token).as_str())
        );
        assert_eq!(r.header("cookie"), None);
    }
    // Nur die Server-ID, nie Inhalte des Termins.
    assert_eq!(log[1].body, b"server_id=10");
    assert!(c.create("1&x=2").await.is_err());
    assert_eq!(u.server.requests().len(), 3);
}

#[tokio::test]
async fn fehlerfaelle_gegen_server() {
    let _g = SERIELL.lock().await;
    relay::set_mode(Mode::Direct);
    let u = U::neu().await;
    let c = u.client();
    let ziel = format!("{API}/server");
    // Abgelaufenes Token: fachlicher Fehler (HTTP 200) oder Status.
    for r in [
        Reply::ok(JSON, r#"{"error":true,"reason":"User not found"}"#),
        Reply::status(401),
        Reply::status(403),
    ] {
        u.server.route("GET", &ziel, r);
        assert!(matches!(c.servers().await, Err(Error::MeetlingAuth)));
    }
    // Weiterleitungen werden nicht verfolgt: Das Token bleibt hier.
    let fremd = HttpServer::start(u.ca.server_config(&[HOST])).await;
    u.server.route(
        "GET",
        &ziel,
        Reply::status(302).header("Location", &format!("{}{ziel}", fremd.base())),
    );
    assert!(matches!(c.servers().await, Err(Error::Meetling(_))));
    assert!(fremd.requests().is_empty());
    // Unbekannter Fehlertext erscheint nicht in der Meldung.
    u.server.route(
        "GET",
        &ziel,
        Reply::ok(JSON, r#"{"error":true,"reason":"geheim"}"#),
    );
    assert!(
        !c.servers()
            .await
            .unwrap_err()
            .to_string()
            .contains("geheim")
    );
    u.server.route(
        "GET",
        &ziel,
        Reply::ok(JSON, vec![b' '; meetling::MAX_RESPONSE + 1]),
    );
    assert!(c.servers().await.is_err());
    // Abmelden mit schon ungültigem Token gilt als erledigt, sonst zählt
    // nur die ausdrückliche Bestätigung.
    let aus = format!("{API}/logout");
    u.server.route(
        "GET",
        &aus,
        Reply::ok(JSON, r#"{"error":true,"reason":"No user loged found"}"#),
    );
    c.logout().await.unwrap();
    u.server.route("GET", &aus, Reply::ok(JSON, "{}"));
    assert!(c.logout().await.is_err());
    // Fremdes Zertifikat: keine Verbindung.
    let falsch = Client::new(
        &Trust::Roots(vec![TestCa::new("Andere CA").root()]),
        meetling::parse_base(&u.server.base()).unwrap(),
        Zeroizing::new(u.token.clone()),
    )
    .unwrap();
    assert!(matches!(falsch.servers().await, Err(Error::Certificate)));
}

/// Bricht die Verbindung nach dem Senden ab, ist der Ausgang unklar; es
/// gibt genau einen Versuch.
#[tokio::test]
async fn anlegen_mit_unklarem_ausgang() {
    let _g = SERIELL.lock().await;
    relay::set_mode(Mode::Direct);
    let ca = TestCa::new("Test-CA Meetling");
    let l = tokio::net::TcpListener::bind((HOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let acceptor = tokio_rustls::TlsAcceptor::from(ca.server_config(&[HOST]));
    let n = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let zaehler = Arc::clone(&n);
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            if let Ok(mut s) = acceptor.accept(tcp).await {
                let mut buf = [0u8; 4096];
                if s.read(&mut buf).await.unwrap_or(0) > 0 {
                    zaehler.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
    });
    let c = Client::new(
        &Trust::Roots(vec![ca.root()]),
        meetling::parse_base(&format!("https://{HOST}:{port}")).unwrap(),
        Zeroizing::new(random_secret()),
    )
    .unwrap();
    assert!(matches!(c.create("1").await, Err(Error::MeetlingUnclear)));
    assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// Antwort des lokalen Proxys auf `CONNECT host:port`.
async fn connect(proxy: u16, port: u16) -> std::io::Result<String> {
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", proxy)).await?;
    c.write_all(format!("CONNECT {HOST}:{port} HTTP/1.1\r\n\r\n").as_bytes())
        .await?;
    let mut buf = [0u8; 256];
    let n = c.read(&mut buf).await?;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

/// Mit Relay laufen API und Anmeldefenster durch den Tunnel; der Proxy des
/// Fensters erlaubt nur die nötigen Ports und endet mit dem Fenster.
#[tokio::test]
async fn relay_fuer_api_und_anmeldefenster() {
    let _g = SERIELL.lock().await;
    let u = U::neu().await;
    let token = format!("{}{}", random_secret(), random_secret());
    let r = RelayServer::start(RelayCfg {
        tls: Some(u.ca.server_config(&[HOST])),
        token: token.clone(),
        forbidden_ports: vec![],
    })
    .await;
    let cfg = || Arc::new(RelayConfig::new(&r.url(), &token, None, u.trust()).unwrap());
    let port = u.server.port();

    relay::set_mode(Mode::Direct);
    assert!(relay::browser_proxy(port).unwrap().is_none());
    assert!(relay::browser_route_current(None));

    relay::set_mode(Mode::Relay(cfg()));
    // Ein direkt verbundenes Fenster passt nicht mehr.
    assert!(!relay::browser_route_current(None));
    u.server
        .route("GET", &format!("{API}/server"), Reply::ok(JSON, "[]"));
    u.client().servers().await.unwrap();
    let ziel = format!("{HOST}:{port}");
    assert_eq!(r.targets(), vec![ziel.clone()]);

    let p = relay::browser_proxy(port).unwrap().unwrap();
    assert!(relay::browser_route_current(Some(&p)));
    assert!(connect(p.port(), port).await.unwrap().contains(" 200 "));
    assert_eq!(r.targets(), vec![ziel.clone(), ziel]);
    assert!(connect(p.port(), 25).await.unwrap().contains(" 403 "));
    assert_eq!(r.targets().len(), 2);
    // Andere Relay-Einstellung: Fenster muss schließen.
    relay::set_mode(Mode::Relay(cfg()));
    assert!(!relay::browser_route_current(Some(&p)));
    let alt = p.port();
    drop(p);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(connect(alt, port).await.is_err());

    // Gesperrter Relay: weder Fenster noch API, nie direkt.
    relay::set_mode(Mode::Blocked("Relay-Token fehlt"));
    assert!(relay::browser_proxy(port).is_err());
    assert!(!relay::browser_route_current(None));
    relay::set_mode(Mode::Direct);
}
