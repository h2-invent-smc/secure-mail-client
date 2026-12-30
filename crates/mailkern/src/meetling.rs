//! Meetling-Konferenzen über die Outlook-Plugin-API von Jitsi-Admin
//! (<https://github.com/H2-invent/jitsi-admin/wiki/Outlook-Plugin-API-Doku>),
//! Vorbild ist das Outlook-Add-in `H2-invent/outlook_plugin_meetling`.
//!
//! Vertrauensgrenze: Die Antworten kommen von außen. Übernommen werden nur
//! geprüfte Felder als einzeiliger Text; HTML oder unbekannte Fehlertexte
//! gelangen nie an die Oberfläche. An Meetling geht nur das Token und die
//! Server-ID, nie ein Inhalt des Termins.
//!
//! Die API kennt keine Idempotenz: Ist der Ausgang beim Anlegen unklar
//! (z. B. Zeitüberschreitung), wird nie automatisch wiederholt.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::tls::{self, Trust};

/// Anmeldung im Browser (liefert das Token als JSON).
const LOGIN_PATH: &str = "room/outlook/plugin/outlooklogin";
const API_PATH: &str = "api/v1/outlook/plugin/";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Größte zulässige Antwort.
pub const MAX_RESPONSE: usize = 256 * 1024;
const MAX_TOKEN: usize = 512;
const MAX_NAME: usize = 200;
const MAX_URL: usize = 2000;
const MAX_SERVERS: usize = 200;
const MAX_NUMBERS: usize = 50;
/// Ort eines Termins mit Meetling-Konferenz (wie im Outlook-Add-in).
pub const LOCATION: &str = "Meetling Konferenz";

fn err(msg: &'static str) -> Error {
    Error::Meetling(msg)
}

// ---------------------------------------------------------------- Adressen

/// Prüft die Adresse der Installation: HTTPS, ohne Zugangsdaten, Abfrage
/// oder Fragment; ein Unterpfad bleibt erhalten, endet immer mit `/`.
/// Ohne Schema wird `https://` ergänzt.
pub fn parse_base(s: &str) -> Result<Url> {
    let s = s.trim();
    let with_scheme = if s.contains("://") {
        s.to_owned()
    } else {
        format!("https://{s}")
    };
    let bad = || Error::InvalidInput("Bitte die HTTPS-Adresse der Meetling-Installation eingeben");
    let mut u = Url::parse(&with_scheme).map_err(|_| bad())?;
    if u.scheme() != "https"
        || u.host_str().is_none_or(str::is_empty)
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.as_str().len() > MAX_URL
    {
        return Err(bad());
    }
    let path = format!("{}/", u.path().trim_end_matches('/'));
    u.set_path(&path);
    Ok(u)
}

/// Adresse der Anmeldung im Browser.
pub fn login_url(base: &Url) -> Result<Url> {
    base.join(LOGIN_PATH).map_err(|_| Error::Protocol)
}

/// Ist `candidate` genau der Anmelde-Endpunkt (ohne Abfrage und Fragment)?
/// Nur dessen Antwort darf ein Token liefern.
pub fn is_login_url(base: &Url, candidate: &Url) -> bool {
    login_url(base).is_ok_and(|l| l == *candidate)
}

/// Darf das Anmeldefenster diese Adresse laden? Nur HTTPS ohne
/// Zugangsdaten und das leere Dokument.
pub fn may_navigate(u: &Url) -> bool {
    u.as_str() == "about:blank"
        || (u.scheme() == "https" && u.username().is_empty() && u.password().is_none())
}

/// Leitet der Server (z. B. hinter einem Proxy) auf den Anmelde-Endpunkt
/// per HTTP zurück, lädt das Fenster stattdessen die bekannte
/// HTTPS-Adresse. Parameter werden nie übernommen.
pub fn returns_via_http(base: &Url, candidate: &Url) -> bool {
    candidate.scheme() == "http"
        && candidate.port().is_none()
        && base.port().is_none()
        && candidate.host_str() == base.host_str()
        && login_url(base).is_ok_and(|l| l.path() == candidate.path())
        && candidate.query().is_none()
        && candidate.fragment().is_none()
        && candidate.username().is_empty()
        && candidate.password().is_none()
}

// --------------------------------------------------------------- Antworten

/// Einzeiliger Text ohne Steuerzeichen, höchstens `max` Zeichen.
fn line(s: &str, max: usize) -> Option<String> {
    let t = s.trim();
    (!t.is_empty() && t.chars().count() <= max && !t.chars().any(char::is_control))
        .then(|| t.to_owned())
}

/// Liest JSON und wertet die fachliche Fehlerantwort (HTTP 200 mit
/// `error: true`) aus. Nur bekannte Gründe werden unterschieden.
fn parse(body: &[u8]) -> Result<Value> {
    if body.len() > MAX_RESPONSE {
        return Err(err("Die Antwort ist zu groß"));
    }
    let v: Value = serde_json::from_slice(body).map_err(|_| {
        err("Der Server liefert keine gültige Antwort. Bitte Adresse und Anmeldung prüfen")
    })?;
    if v.get("error").and_then(Value::as_bool) == Some(true) {
        return Err(match v.get("reason").and_then(Value::as_str) {
            Some("No user loged in" | "No user loged found" | "User not found") => {
                Error::MeetlingAuth
            }
            Some("Server not found" | "Server not allowed for user") => {
                err("Dieser Konferenzserver steht dir nicht zur Verfügung")
            }
            _ => err("Der Server meldet einen Fehler"),
        });
    }
    Ok(v)
}

/// Ergebnis der Anmeldung.
pub struct Login {
    pub token: Zeroizing<String>,
    pub name: String,
}

/// Prüft ein Token: 1 bis 512 sichtbare ASCII-Zeichen.
fn check_token(t: &str) -> Result<()> {
    if (1..=MAX_TOKEN).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(err("Das Anmeldetoken ist ungültig"))
    }
}

/// Antwort des Anmelde-Endpunkts: `{"token": "…", "name": "…"}`.
pub fn parse_login(body: &str) -> Result<Login> {
    #[derive(Deserialize)]
    struct Raw {
        token: String,
        name: String,
    }
    let bad = || err("Die Antwort der Anmeldung ist ungültig");
    parse(body.trim().as_bytes())?;
    // Direkt aus dem Text: doppelte Felder werden abgelehnt.
    let raw: Raw = serde_json::from_str(body.trim()).map_err(|_| bad())?;
    let token = Zeroizing::new(raw.token);
    check_token(&token)?;
    Ok(Login {
        token,
        name: line(&raw.name, MAX_NAME).unwrap_or_else(|| "Unbekannt".to_owned()),
    })
}

/// Konferenzserver, den der Nutzer verwenden darf. Die ID geht als Text an
/// die Oberfläche (große Zahlen bleiben genau).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Server {
    pub id: String,
    pub name: String,
}

pub fn parse_servers(body: &[u8]) -> Result<Vec<Server>> {
    let bad = || err("Die Serverliste ist ungültig");
    let v = parse(body)?;
    let list = v.as_array().ok_or_else(bad)?;
    if list.len() > MAX_SERVERS {
        return Err(bad());
    }
    let mut out: Vec<Server> = Vec::with_capacity(list.len());
    for s in list {
        let id = s
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(bad)?
            .to_string();
        let name = s
            .get("name")
            .and_then(Value::as_str)
            .and_then(|n| line(n, MAX_NAME))
            .ok_or_else(bad)?;
        if out.iter().any(|o| o.id == id) {
            return Err(bad());
        }
        out.push(Server { id, name });
    }
    Ok(out)
}

/// Angelegte Konferenz, fertig zum Einfügen in einen Termin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conference {
    pub url: String,
    /// Link zum Bearbeiten (nur für Moderatoren); fehlt, wenn der Server
    /// keine Konferenz-ID liefert.
    pub edit_url: Option<String>,
    /// Text für die Notiz: Teilnahmelink, Einwahl, Bearbeitungslink.
    pub text: String,
    /// Wie `text`, aber ohne Bearbeitungslink: für andere Teilnehmer.
    pub invite: String,
    pub location: &'static str,
}

/// Teilnahmelink: HTTP(S) ohne Zugangsdaten. Er wird unverändert
/// eingefügt und nie vom Kern abgerufen.
fn participant_url(s: &str) -> Option<String> {
    if s.len() > MAX_URL || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let u = Url::parse(s).ok()?;
    (matches!(u.scheme(), "https" | "http")
        && u.host_str().is_some_and(|h| !h.is_empty())
        && u.username().is_empty()
        && u.password().is_none())
    .then(|| s.to_owned())
}

/// Wertet die Antwort auf das Anlegen aus. Ungültige Angaben zu Einwahl
/// oder ID werden ausgelassen: Die Konferenz besteht bereits.
pub fn parse_conference(base: &Url, body: &[u8]) -> Result<Conference> {
    let v = parse(body)?;
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .and_then(participant_url)
        .ok_or(err(
            "Die Konferenz wurde angelegt, der Server liefert aber keinen gültigen Link",
        ))?;
    let id = match v.get("id") {
        Some(Value::Number(n)) => n.as_u64().map(|n| n.to_string()),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
    .filter(|s| {
        s.len() <= 40 && s.bytes().all(|b| b.is_ascii_digit()) && s.bytes().any(|b| b != b'0')
    });
    let edit_url = id.map(|id| format!("{base}room/dashboard?editConference_id={id}"));
    let phone = v.get("phone");
    let numbers: Vec<(String, String)> = phone
        .and_then(|p| p.get("numbers"))
        .and_then(|n| n.get("numbers"))
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, n)| Some((line(k, 40)?, line(n.as_str()?, 60)?)))
                .take(MAX_NUMBERS)
                .collect()
        })
        .unwrap_or_default();
    // Als Text: führende Nullen der PIN bleiben erhalten.
    let pin = phone
        .and_then(|p| p.get("dialIn"))
        .and_then(Value::as_str)
        .and_then(|p| line(p, 40));

    let mut text = format!("Meetling-Konferenz\nTeilnehmen: {url}\n");
    if !numbers.is_empty() {
        text.push_str("\nEinwahlnummern:\n");
        for (land, n) in &numbers {
            text.push_str(&format!("{land}: {n}\n"));
        }
    }
    if let Some(p) = &pin {
        text.push_str(&format!("\nEinwahl-PIN: {p}\n"));
    }
    let invite = text.trim_end().to_owned();
    if let Some(e) = &edit_url {
        text.push_str(&format!(
            "\nKonferenz in Meetling bearbeiten (nur für Moderatoren):\n{e}\n"
        ));
    }
    Ok(Conference {
        url,
        edit_url,
        text: text.trim_end().to_owned(),
        invite,
        location: LOCATION,
    })
}

// ------------------------------------------------------------------ Client

/// Verbindung zu einer Installation mit dem Token des Nutzers. Läuft über
/// den Relay, falls eingestellt; ohne Cookies und ohne Weiterleitungen,
/// damit das Token nie an eine andere Adresse geht.
pub struct Client {
    http: reqwest::Client,
    base: Url,
    token: Zeroizing<String>,
}

impl Client {
    pub fn new(trust: &Trust, base: Url, token: Zeroizing<String>) -> Result<Client> {
        check_token(&token)?;
        let tls = tls::client_config(trust)?;
        let http = crate::relay::http_builder(reqwest::Client::builder())?
            .tls_backend_preconfigured((*tls).clone())
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent("SecureMailclient")
            .referer(false)
            .build()
            .map_err(|_| Error::Tls)?;
        Ok(Client { http, base, token })
    }

    async fn send(&self, action: &str, form: Option<&str>) -> Result<Vec<u8>> {
        let url = self
            .base
            .join(API_PATH)
            .and_then(|u| u.join(action))
            .map_err(|_| Error::Protocol)?;
        let req = match form {
            Some(f) => self
                .http
                .post(url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(f.to_owned()),
            None => self.http.get(url),
        };
        // Beim Anlegen: Brach die Verbindung erst nach dem Aufbau ab, kann
        // die Anfrage angekommen sein.
        let failed = |e: reqwest::Error| {
            let sent = !e.is_connect();
            match crate::dav::client::classify(e) {
                Error::Timeout | Error::Connect if sent && form.is_some() => Error::MeetlingUnclear,
                other => other,
            }
        };
        let mut resp = req
            .bearer_auth(self.token.as_str())
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(failed)?;
        match resp.status().as_u16() {
            200..=299 => {}
            401 | 403 => return Err(Error::MeetlingAuth),
            300..=399 => {
                return Err(err(
                    "Der Server leitet um. Bitte die Adresse der Installation prüfen",
                ));
            }
            404 => {
                return Err(err(
                    "Unter dieser Adresse gibt es keine Meetling-Schnittstelle",
                ));
            }
            _ => return Err(err("Der Server meldet einen Fehler")),
        }
        let mut body = Vec::new();
        while let Some(c) = resp.chunk().await.map_err(failed)? {
            if body.len() + c.len() > MAX_RESPONSE {
                return Err(err("Die Antwort ist zu groß"));
            }
            body.extend_from_slice(&c);
        }
        Ok(body)
    }

    pub async fn servers(&self) -> Result<Vec<Server>> {
        parse_servers(&self.send("server", None).await?)
    }

    /// Legt eine Konferenz an. Bei Zeitüberschreitung oder Abbruch nach dem
    /// Senden ist der Ausgang unklar ([`Error::MeetlingUnclear`]).
    pub async fn create(&self, server_id: &str) -> Result<Conference> {
        if server_id.is_empty()
            || server_id.len() > 20
            || !server_id.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Error::InvalidInput("Konferenzserver ist ungültig"));
        }
        let form = format!("server_id={server_id}");
        let body = self.send("createConference", Some(&form)).await?;
        parse_conference(&self.base, &body)
    }

    /// Widerruft das Token auf dem Server. Es gilt je Nutzer, also auch für
    /// das Outlook-Add-in. War es schon ungültig, gilt das als erledigt.
    pub async fn logout(&self) -> Result<()> {
        match self.send("logout", None).await.and_then(|b| parse(&b)) {
            Ok(v) if v.get("token").is_some_and(Value::is_null) => Ok(()),
            Ok(_) => Err(err("Die Abmeldung wurde nicht bestätigt")),
            Err(Error::MeetlingAuth) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

// ------------------------------------------------------------- Einstellung

const KEY: &str = "meetling";

/// Angemeldete Installation (im Tresor; das Token liegt im Schlüsselbund).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub url: String,
    pub name: String,
}

impl Account {
    pub fn base(&self) -> Result<Url> {
        parse_base(&self.url)
    }
}

pub fn account(conn: &rusqlite::Connection) -> Result<Option<Account>> {
    Ok(crate::store::get_setting(conn, KEY)?
        .and_then(|v| serde_json::from_str::<Account>(&v).ok())
        .filter(|a| a.base().is_ok()))
}

pub fn set_account(conn: &rusqlite::Connection, a: Option<&Account>) -> Result<()> {
    match a {
        Some(a) => {
            let v = serde_json::to_string(a).map_err(|_| Error::Protocol)?;
            crate::store::set_setting(conn, KEY, &v)
        }
        None => {
            conn.execute("DELETE FROM settings WHERE key = ?1", [KEY])?;
            Ok(())
        }
    }
}
