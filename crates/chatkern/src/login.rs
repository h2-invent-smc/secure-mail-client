//! Homeserver finden, anmelden und abmelden.
//!
//! - Anmeldung im Systembrowser (OAuth 2.0 mit PKCE), wenn der Homeserver sie
//!   anbietet, sonst über das ältere SSO im Browser oder mit Benutzername und
//!   Passwort.
//! - Den Rückweg aus dem Browser nimmt ein Anschluss nur auf 127.0.0.1
//!   entgegen, nur für diese eine Anmeldung und höchstens fünf Minuten.
//! - Das Passwort bleibt nicht gespeichert, nur die Token der Sitzung.

use std::time::Duration;

use matrix_sdk::AuthSession;
use matrix_sdk::authentication::oauth::ClientRegistrationData;
use matrix_sdk::authentication::oauth::registration::{
    ApplicationType, ClientMetadata, Localized, OAuthGrantType,
};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedDeviceId, OwnedUserId};
use matrix_sdk::utils::UrlOrQuery;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;
use zeroize::Zeroizing;

use crate::{Chat, Error, Net, Result, Session, Tokens, http};

const APP_NAME: &str = "Secure Mailclient";
const APP_URL: &str = "https://github.com/h2-invent-smc/secure-mail-client";
const BROWSER_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Eine Verbindung zum Rückweg: so lange und so viel höchstens.
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(5);
const CALLBACK_MAX: usize = 8 * 1024;
const MAX_INPUT: usize = 500;

/// Art der Anmeldung, die der Homeserver anbietet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Im Systembrowser (OAuth 2.0 oder das ältere SSO).
    Browser,
    /// Im Systembrowser (SSO) oder mit Benutzername und Passwort.
    Choice,
    /// Benutzername und Passwort.
    Password,
}

/// Gefundener Homeserver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub homeserver: Url,
    /// Eingegebene Matrix-Adresse (`@name:example.org`), falls vollständig.
    pub user: Option<String>,
    pub method: Method,
}

/// Eingabe des Nutzers: Matrix-Adresse, Domain oder Adresse des Homeservers.
#[derive(Debug, PartialEq, Eq)]
enum Input {
    Homeserver(Url),
    Name { domain: Url, user: Option<String> },
}

fn parse_input(s: &str) -> Result<Input> {
    let s = s.trim();
    if s.is_empty() || s.len() > MAX_INPUT {
        return Err(Error::InvalidServer);
    }
    if s.contains("://") {
        let u = Url::parse(s).map_err(|_| Error::InvalidServer)?;
        crate::check_url(&u)?;
        return Ok(Input::Homeserver(u));
    }
    let (user, name) = match s.strip_prefix('@') {
        Some(_) => {
            let id = OwnedUserId::try_from(s).map_err(|_| Error::InvalidServer)?;
            let name = id.server_name().as_str().to_owned();
            (Some(s.to_owned()), name)
        }
        None => (None, s.to_owned()),
    };
    if name.contains(['/', '?', '#', '@', '\\']) || name.contains(char::is_whitespace) {
        return Err(Error::InvalidServer);
    }
    let domain = Url::parse(&format!("https://{name}/")).map_err(|_| Error::InvalidServer)?;
    crate::check_url(&domain)?;
    Ok(Input::Name { domain, user })
}

/// Antwort von `/.well-known/matrix/client`.
fn well_known(body: &[u8]) -> Result<Url> {
    #[derive(Deserialize)]
    struct Base {
        base_url: String,
    }
    #[derive(Deserialize)]
    struct WellKnown {
        #[serde(rename = "m.homeserver")]
        homeserver: Base,
    }
    let w: WellKnown = serde_json::from_slice(body).map_err(|_| Error::NoServer)?;
    let u = Url::parse(&w.homeserver.base_url).map_err(|_| Error::NoServer)?;
    crate::check_url(&u).map_err(|_| Error::NoServer)?;
    Ok(u)
}

/// Findet den Homeserver zur Eingabe und fragt, wie man sich dort anmeldet.
pub async fn discover(input: &str, net: impl Into<Net>) -> Result<Server> {
    let net = net.into();
    let again = Net {
        tls: net.tls.clone(),
        proxy: net.proxy.clone(),
    };
    let direct = http::client(again, 0)?;
    let (homeserver, user) = match parse_input(input)? {
        Input::Homeserver(u) => (u, None),
        Input::Name { domain, user } => {
            let c = http::client(net, 3)?;
            let url = http::endpoint(&domain, "/.well-known/matrix/client")?;
            let found = match http::send(c.get(url)).await {
                Ok((200, body)) => well_known(&body)?,
                // Ohne Eintrag gilt die Domain selbst.
                Ok((404, _)) => domain,
                Ok(_) => return Err(Error::NoServer),
                Err(e) => return Err(e),
            };
            (found, user)
        }
    };
    #[derive(Deserialize)]
    struct Versions {
        versions: Vec<String>,
    }
    let v: Option<Versions> = http::get_json(
        &direct,
        http::endpoint(&homeserver, "/_matrix/client/versions")?,
    )
    .await?;
    if v.is_none_or(|v| v.versions.is_empty()) {
        return Err(Error::NoServer);
    }
    let method = method(&direct, &homeserver).await?;
    Ok(Server {
        homeserver,
        user,
        method,
    })
}

async fn method(c: &reqwest::Client, homeserver: &Url) -> Result<Method> {
    if auth_metadata(c, homeserver).await?.is_some() {
        return Ok(Method::Browser);
    }
    #[derive(Deserialize)]
    struct Flow {
        #[serde(rename = "type")]
        kind: String,
    }
    #[derive(Deserialize)]
    struct Flows {
        flows: Vec<Flow>,
    }
    let f: Option<Flows> =
        http::get_json(c, http::endpoint(homeserver, "/_matrix/client/v3/login")?).await?;
    let flows = f.ok_or(Error::NoServer)?.flows;
    let offers = |kind: &str| flows.iter().any(|f| f.kind == kind);
    match (offers("m.login.sso"), offers("m.login.password")) {
        (true, true) => Ok(Method::Choice),
        (true, false) => Ok(Method::Browser),
        (false, true) => Ok(Method::Password),
        (false, false) => Err(Error::NoLogin),
    }
}

#[derive(Deserialize)]
pub(crate) struct AuthMetadata {
    #[serde(rename = "issuer")]
    _issuer: String,
    pub token_endpoint: Url,
}

/// Angaben zur Anmeldung mit OAuth 2.0. `None`: gibt es dort nicht.
pub(crate) async fn auth_metadata(
    c: &reqwest::Client,
    homeserver: &Url,
) -> Result<Option<AuthMetadata>> {
    for path in [
        "/_matrix/client/v1/auth_metadata",
        "/_matrix/client/unstable/org.matrix.msc2965/auth_metadata",
    ] {
        if let Some(m) =
            http::get_json::<AuthMetadata>(c, http::endpoint(homeserver, path)?).await?
        {
            return Ok(Some(m).filter(|m| m.token_endpoint.scheme() == "https"));
        }
    }
    Ok(None)
}

/// Bekanntes Gerät, das sich erneut anmeldet: Es behält seine Schlüssel.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    pub user_id: &'a str,
    pub device_id: &'a str,
}

/// Meldet mit Benutzername und Passwort an.
pub async fn with_password(
    chat: &Chat,
    user: &str,
    password: &str,
    known: Option<Known<'_>>,
) -> Result<Session> {
    let client = chat.client()?;
    let auth = client.matrix_auth();
    let mut b = auth
        .login_username(user.trim(), password)
        .initial_device_display_name(APP_NAME);
    if let Some(k) = known {
        b = b.device_id(k.device_id);
    }
    let login: crate::Boxed<'_, _> = Box::pin(async move { b.send().await });
    chat.begin(login).await?.map_err(|e| login_error(&e))?;
    finish(chat, known).await
}

/// Meldet im Systembrowser an: mit OAuth 2.0, sonst über das ältere SSO.
/// `open` öffnet dort die Adresse.
pub async fn with_browser(
    chat: &Chat,
    user: Option<&str>,
    known: Option<Known<'_>>,
    open: impl FnOnce(&Url) -> bool,
) -> Result<Session> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| Error::Browser)?;
    let port = listener.local_addr().map_err(|_| Error::Browser)?.port();
    let back = Url::parse(&format!("http://127.0.0.1:{port}/")).map_err(|_| Error::Browser)?;
    if auth_metadata(&chat.http, &chat.homeserver).await?.is_none() {
        return with_sso(chat, &listener, back, known, open).await;
    }

    let mut meta = ClientMetadata::new(
        ApplicationType::Native,
        vec![OAuthGrantType::AuthorizationCode {
            redirect_uris: vec![back.clone()],
        }],
        Localized::new(Url::parse(APP_URL).map_err(|_| Error::Browser)?, []),
    );
    meta.client_name = Some(Localized::new(APP_NAME.to_owned(), []));
    let meta = Raw::new(&meta).map_err(|_| Error::Browser)?;
    let oauth = chat.client()?.oauth();
    let mut b = oauth.login(
        back,
        known.map(|k| OwnedDeviceId::from(k.device_id)),
        Some(ClientRegistrationData::new(meta)),
        None,
    );
    let hint = known.map(|k| k.user_id).or(user);
    if let Some(id) = hint.and_then(|u| OwnedUserId::try_from(u).ok()) {
        b = b.user_id_hint(&id);
    }
    let build: crate::Boxed<'_, _> = Box::pin(b.build());
    let data = build.await.map_err(|e| {
        let e = matrix_sdk::Error::from(e);
        login_error(&e)
    })?;
    // Fremde Angabe des Servers: nur eine Webseite öffnen, nie ein Programm.
    if data.url.scheme() != "https" || !open(&data.url) {
        oauth.abort_login(&data.state).await;
        return Err(Error::Browser);
    }
    let query = tokio::time::timeout(BROWSER_TIMEOUT, callback(&listener, data.state.secret()))
        .await
        .map_err(|_| Error::BrowserTimeout);
    let query = match query {
        Ok(q) => q,
        Err(e) => {
            oauth.abort_login(&data.state).await;
            return Err(e);
        }
    };
    chat.check()?;
    let done: crate::Boxed<'_, _> = Box::pin(oauth.finish_login(UrlOrQuery::Query(query)));
    chat.begin(done).await?.map_err(|e| login_error(&e))?;
    finish(chat, known).await
}

/// Älteres SSO (`m.login.sso`): Der Homeserver leitet den Browser mit einem
/// Einmal-Token zurück. Einen eigenen `state` kennt das Verfahren nicht; er
/// steht deshalb in der Rückkehradresse.
async fn with_sso(
    chat: &Chat,
    listener: &TcpListener,
    mut back: Url,
    known: Option<Known<'_>>,
    open: impl FnOnce(&Url) -> bool,
) -> Result<Session> {
    let state = random_state()?;
    back.query_pairs_mut().append_pair("state", &state);
    let auth = chat.client()?.matrix_auth();
    let url: crate::Boxed<'_, _> = Box::pin(auth.get_sso_login_url(back.as_str(), None));
    let url = url.await.map_err(|e| login_error(&e))?;
    let url = Url::parse(&url).map_err(|_| Error::Browser)?;
    if url.scheme() != "https" || !open(&url) {
        return Err(Error::Browser);
    }
    let query = tokio::time::timeout(BROWSER_TIMEOUT, callback(listener, &state))
        .await
        .map_err(|_| Error::BrowserTimeout)?;
    let query = Zeroizing::new(query);
    let token = login_token(&query).ok_or(Error::LoginFailed)?;
    let mut b = auth
        .login_token(&token)
        .initial_device_display_name(APP_NAME);
    if let Some(k) = known {
        b = b.device_id(k.device_id);
    }
    let login: crate::Boxed<'_, _> = Box::pin(async move { b.send().await });
    chat.begin(login).await?.map_err(|e| login_error(&e))?;
    finish(chat, known).await
}

fn random_state() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|_| Error::Browser)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// Genau ein Einmal-Token aus der Rückkehradresse.
fn login_token(query: &str) -> Option<Zeroizing<String>> {
    let mut all = url::form_urlencoded::parse(query.as_bytes()).filter(|(k, _)| k == "loginToken");
    let (_, t) = all.next()?;
    (!t.is_empty() && all.next().is_none()).then(|| Zeroizing::new(t.into_owned()))
}

/// Wartet auf die Rückkehr aus dem Browser mit dem erwarteten `state`.
/// Andere Anfragen (fremde Programme, `favicon.ico`) zählen nicht.
async fn callback(listener: &TcpListener, state: &str) -> String {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let state = state.to_owned();
    loop {
        tokio::select! {
            q = rx.recv() => if let Some(q) = q { return q },
            c = listener.accept() => {
                let Ok((mut s, _)) = c else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                // Nebeneinander: Eine stille Verbindung hält nichts auf.
                let (tx, state) = (tx.clone(), state.clone());
                tokio::spawn(async move {
                    let r = tokio::time::timeout(CALLBACK_TIMEOUT, answer(&mut s, &state)).await;
                    if let Ok(Some(q)) = r {
                        let _ = tx.try_send(q);
                    }
                });
            }
        }
    }
}

async fn answer(s: &mut TcpStream, state: &str) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 || buf.len() + n > CALLBACK_MAX {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let query = callback_query(&buf, state);
    let (status, text) = match query {
        Some(_) => (
            "200 OK",
            "Zurück zum Secure Mailclient. Dieses Fenster kann geschlossen werden.",
        ),
        None => ("404 Not Found", "Nicht gefunden."),
    };
    let body = format!(
        "<!doctype html><html lang=\"de\"><meta charset=\"utf-8\"><title>Secure Mailclient</title><p>{text}</p></html>"
    );
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(reply.as_bytes()).await;
    let _ = s.shutdown().await;
    query
}

/// Abfrage aus `GET /?…`, wenn sie zu dieser Anmeldung gehört.
fn callback_query(request: &[u8], state: &str) -> Option<String> {
    let line = request.split(|b| *b == b'\r').next()?;
    let line = std::str::from_utf8(line).ok()?;
    let query = line
        .strip_prefix("GET /?")?
        .strip_suffix(" HTTP/1.1")
        .filter(|q| !q.contains(char::is_whitespace))?;
    let mut states = url::form_urlencoded::parse(query.as_bytes()).filter(|(k, _)| k == "state");
    let ours = states.next().is_some_and(|(_, v)| v == state) && states.next().is_none();
    ours.then(|| query.to_owned())
}

/// Angaben zur neuen Sitzung. Meldet sich ein anderes Konto an, als im Tresor
/// steht, endet die Sitzung sofort wieder.
async fn finish(chat: &Chat, known: Option<Known<'_>>) -> Result<Session> {
    let session = chat.session()?;
    if known.is_some_and(|k| k.user_id != session.user_id) {
        let _ = chat.logout().await;
        return Err(Error::OtherAccount);
    }
    Ok(session)
}

fn login_error(e: &matrix_sdk::Error) -> Error {
    use matrix_sdk::ruma::api::error::ErrorKind;
    match e.client_api_error_kind() {
        Some(ErrorKind::Forbidden) => Error::BadLogin,
        Some(ErrorKind::UserDeactivated) => Error::BadLogin,
        Some(ErrorKind::LimitExceeded(_)) => Error::TooMany,
        Some(_) => Error::LoginFailed,
        None if crate::is_certificate(e) => Error::Certificate,
        None if crate::is_network(e) => Error::Connect,
        None => Error::LoginFailed,
    }
}

impl Chat {
    /// Stellt eine gespeicherte Sitzung wieder her.
    pub async fn restore(&self, s: &Session) -> Result<()> {
        let client = self.client()?;
        let restore: crate::Boxed<'_, _> = Box::pin(client.restore_session(s.to_sdk()?));
        self.begin(restore).await?.map_err(|_| Error::Store)?;
        self.check()
    }

    /// Die angemeldete Sitzung samt aktueller Token.
    pub fn session(&self) -> Result<Session> {
        let client = self.client()?;
        let (meta, tokens, client_id) = match client.session().ok_or(Error::LoginFailed)? {
            AuthSession::Matrix(s) => (s.meta, s.tokens, None),
            AuthSession::OAuth(s) => {
                let id = s.client_id.as_str().to_owned();
                (s.user.meta, s.user.tokens, Some(id))
            }
            _ => return Err(Error::LoginFailed),
        };
        Ok(Session {
            homeserver: self.homeserver.clone(),
            user_id: meta.user_id.to_string(),
            device_id: meta.device_id.to_string(),
            client_id,
            tokens: Tokens::from_sdk(tokens),
        })
    }

    /// Beendet die Sitzung auf dem Server. Die Daten im Tresor löscht danach
    /// [`crate::clear`].
    pub async fn logout(&self) -> Result<()> {
        let client = self.client()?;
        let logout: crate::Boxed<'_, _> = Box::pin(client.logout());
        let r = logout.await;
        r.map_err(|e| {
            if crate::is_network(&e) {
                Error::Connect
            } else {
                Error::LoginFailed
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genau_ein_einmal_token() {
        let t = |q: &str| login_token(q).map(|t| t.to_string());
        assert_eq!(t("state=a&loginToken=x%2By"), Some("x+y".into()));
        for q in ["", "state=a", "loginToken=", "loginToken=a&loginToken=b"] {
            assert_eq!(t(q), None, "{q}");
        }
        assert_ne!(random_state().unwrap(), random_state().unwrap());
    }

    #[test]
    fn eingabe() {
        let name = |d: &str, u: Option<&str>| Input::Name {
            domain: Url::parse(d).unwrap(),
            user: u.map(str::to_owned),
        };
        assert_eq!(
            parse_input(" @erika:example.org ").unwrap(),
            name("https://example.org/", Some("@erika:example.org"))
        );
        assert_eq!(
            parse_input("example.org:8448").unwrap(),
            name("https://example.org:8448/", None)
        );
        assert_eq!(
            parse_input("https://matrix.example.org").unwrap(),
            Input::Homeserver(Url::parse("https://matrix.example.org").unwrap())
        );
        for bad in [
            "",
            "@erika",
            "@erika:",
            "erika@example.org",
            "http://matrix.example.org",
            "https://a:b@matrix.example.org",
            "file:///etc/passwd",
            "example.org/pfad",
            "example.org?x=1",
            "zwei worte",
        ] {
            assert!(parse_input(bad).is_err(), "{bad}");
        }
        assert!(parse_input(&"a".repeat(501)).is_err());
    }

    #[test]
    fn well_known_nur_https() {
        let ok = br#"{"m.homeserver":{"base_url":"https://matrix.example.org/"},"x":1}"#;
        assert_eq!(
            well_known(ok).unwrap().as_str(),
            "https://matrix.example.org/"
        );
        for bad in [
            "",
            "{}",
            r#"{"m.homeserver":{}}"#,
            r#"{"m.homeserver":{"base_url":"http://matrix.example.org"}}"#,
            r#"{"m.homeserver":{"base_url":"https://a:b@matrix.example.org"}}"#,
            r#"{"m.homeserver":{"base_url":"javascript:alert(1)"}}"#,
        ] {
            assert!(well_known(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn rueckweg_nur_mit_passendem_state() {
        let q = |s: &str| callback_query(s.as_bytes(), "abc");
        assert_eq!(
            q("GET /?code=1&state=abc HTTP/1.1\r\nHost: x\r\n\r\n").as_deref(),
            Some("code=1&state=abc")
        );
        for bad in [
            "GET /?code=1&state=abd HTTP/1.1\r\n\r\n",
            "GET /?code=1 HTTP/1.1\r\n\r\n",
            "GET /?state=abc&state=x HTTP/1.1\r\n\r\n",
            "GET /favicon.ico HTTP/1.1\r\n\r\n",
            "POST /?code=1&state=abc HTTP/1.1\r\n\r\n",
            "GET /x?code=1&state=abc HTTP/1.1\r\n\r\n",
            "\u{fffd}",
        ] {
            assert!(q(bad).is_none(), "{bad}");
        }
    }
}
