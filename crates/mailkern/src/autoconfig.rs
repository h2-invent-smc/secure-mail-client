//! Konfiguration vom Relay (Schema `smc-config.v1`, `GET /v1/config`).
//!
//! Vertrauensgrenze: Die Antwort kommt vom Relay des Nutzers, wird aber wie
//! jede fremde Eingabe geprüft (gleiche Regeln wie bei manueller
//! Einrichtung). Passwörter bleiben im Arbeitsspeicher (`Zeroizing`) und
//! gehen nur in den Schlüsselbund. Welche Einträge vom Relay stammen, steht
//! im Tresor (`settings`, Schlüssel `relay_managed`); diese Einträge sind
//! schreibgeschützt.
//!
//! Remote-Wipe (`smc-config.v2`, Feature 40): Statt einer Config kann der
//! Relay eine Wipe-Anweisung liefern. Gelöscht wird nur auf eine vollständig
//! geprüfte Anweisung; alles andere (andere Version, Felder, Werte) ist ein
//! Fehler und löscht nichts.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::account::{NewAccount, Security, Server};
use crate::error::{Error, Result};
use crate::sip::{SipAccount, SipTransport};

/// Schema-Version.
pub const VERSION: u32 = 1;
/// Schema-Version mit Aliasen je Konto (`smc-config.v3`, #152): wie
/// Version 1 plus optionales Feld `aliases`. In Version 1 sind Aliase ein
/// Fehler.
pub const ALIAS_VERSION: u32 = 3;
/// Schema-Version mit vorgegebener Meetling-Adresse (`smc-config.v5`): wie
/// Version 3 plus optionales Feld `meetling`; in älteren Versionen ein
/// Fehler.
pub const MEETLING_VERSION: u32 = 5;
/// Schema-Version mit SIP-Zugang (`smc-config.v6`): wie Version 5 plus
/// optionales Objekt `sip`. In älteren Versionen ist `sip` ein Fehler.
pub const SIP_VERSION: u32 = 6;
/// Schema-Version mit Verbindungsart (`smc-config.v7`): wie Version 6 plus
/// `transport` (ohne Angabe TLS) und `srtp` in `sip`. In Version 6 sind beide ein Fehler.
pub const SIP_TRANSPORT_VERSION: u32 = 7;
/// Schema-Version mit Schaltern (`smc-config.v8`): wie Version 7 plus
/// `phone` (Telefon anzeigen) und `chat` (Matrix-Chat anzeigen, Homeserver).
/// In älteren Versionen sind beide ein Fehler.
pub const SWITCH_VERSION: u32 = 8;
const MAX_ENTRIES: usize = 20;
const MAX_PASSWORD: usize = 1024;
const MANAGED_KEY: &str = "relay_managed";

/// Passwort, das nach dem Einlesen überschrieben wird.
struct Secret(Zeroizing<String>);

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(d).map(|s| Secret(Zeroizing::new(s)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawServer {
    host: String,
    port: u16,
    security: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAccount {
    id: String,
    name: String,
    email: String,
    username: String,
    password: Secret,
    imap: RawServer,
    smtp: RawServer,
    #[serde(default)]
    aliases: Option<Vec<RawAlias>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAlias {
    email: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDav {
    id: String,
    name: String,
    url: String,
    username: String,
    password: Secret,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSip {
    server: String,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    transport: Option<SipTransport>,
    #[serde(default)]
    srtp: Option<bool>,
    #[serde(default)]
    domain: Option<String>,
    username: String,
    #[serde(default)]
    auth_username: Option<String>,
    password: Secret,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMeetling {
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPhone {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChat {
    enabled: bool,
    #[serde(default)]
    homeserver: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    version: u32,
    #[serde(default, deserialize_with = "null_as_empty")]
    accounts: Vec<RawAccount>,
    #[serde(default, deserialize_with = "null_as_empty")]
    dav: Vec<RawDav>,
    #[serde(default)]
    sip: Option<RawSip>,
    meetling: Option<RawMeetling>,
    #[serde(default)]
    phone: Option<RawPhone>,
    #[serde(default)]
    chat: Option<RawChat>,
}

/// Fehlende Liste oder `null` gilt als leer: Der Relay (Go) schreibt eine
/// nicht angegebene Liste als `null` (Issue #95).
fn null_as_empty<'de, D, T>(d: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// Geprüftes Mailkonto aus der Konfiguration.
pub struct ManagedAccount {
    pub id: String,
    pub account: NewAccount,
    pub password: Zeroizing<String>,
    /// Geprüfte Aliase (Adresse, Anzeigename); leer in Version 1.
    pub aliases: Vec<(String, Option<String>)>,
}

/// Geprüfter DAV-Server aus der Konfiguration.
pub struct ManagedDav {
    pub id: String,
    pub name: String,
    pub url: url::Url,
    pub username: String,
    pub password: Zeroizing<String>,
}

/// Geprüfter SIP-Zugang aus der Konfiguration.
pub struct ManagedSip {
    pub account: SipAccount,
    pub password: Zeroizing<String>,
}

/// Vorgabe für den Matrix-Chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedChat {
    pub enabled: bool,
    /// Vorgegebener Homeserver; ohne ihn wählt der Nutzer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homeserver: Option<String>,
}

/// Geprüfte Konfiguration.
pub struct ClientConfig {
    pub accounts: Vec<ManagedAccount>,
    pub dav: Vec<ManagedDav>,
    pub sip: Option<ManagedSip>,
    /// Vorgegebene Meetling-Installation (Version 5).
    pub meetling: Option<url::Url>,
    /// Telefon anzeigen (Version 8).
    pub phone: Option<bool>,
    /// Matrix-Chat (Version 8).
    pub chat: Option<ManagedChat>,
}

impl std::fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig")
            .field("accounts", &self.accounts.len())
            .field("dav", &self.dav.len())
            .field("sip", &self.sip.is_some())
            .field("meetling", &self.meetling.is_some())
            .field("phone", &self.phone)
            .field("chat", &self.chat.is_some())
            .finish()
    }
}

fn check_id(id: &str, seen: &mut Vec<String>) -> Result<()> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(Error::InvalidInput("Relay-Konfiguration: ungültige id"));
    }
    if seen.iter().any(|s| s == id) {
        return Err(Error::InvalidInput("Relay-Konfiguration: id doppelt"));
    }
    seen.push(id.to_owned());
    Ok(())
}

fn check_password(p: &str) -> Result<()> {
    if p.is_empty() || p.len() > MAX_PASSWORD || p.chars().any(char::is_control) {
        return Err(Error::InvalidInput(
            "Relay-Konfiguration: Passwort fehlt oder ist ungültig",
        ));
    }
    Ok(())
}

/// Aliase eines Kontos (ab Version 3): gleiche Regeln wie beim Relay.
fn check_aliases(
    version: u32,
    account_email: &str,
    raw: Option<Vec<RawAlias>>,
) -> Result<Vec<(String, Option<String>)>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let bad = || Error::InvalidInput("Relay-Konfiguration: ungültige Aliase");
    if !is_config(version) || version < ALIAS_VERSION || raw.len() > crate::aliases::MAX_ALIASES {
        return Err(bad());
    }
    let mut v: Vec<(String, Option<String>)> = Vec::with_capacity(raw.len());
    for al in raw {
        // Leerer Name gilt beim Relay als „nicht angegeben“.
        let name = al.name.filter(|n| !n.is_empty());
        let (e, n) = crate::aliases::validate(&al.email, name.as_deref()).map_err(|_| bad())?;
        if e.eq_ignore_ascii_case(account_email)
            || v.iter().any(|(x, _)| x.eq_ignore_ascii_case(&e))
        {
            return Err(bad());
        }
        v.push((e, n));
    }
    Ok(v)
}

fn server(s: RawServer) -> Result<Server> {
    Ok(Server {
        host: s.host,
        port: s.port,
        security: Security::parse(&s.security)?,
    })
}

/// Versionen, deren Inhalt eine Config ist.
fn is_config(version: u32) -> bool {
    matches!(
        version,
        VERSION
            | ALIAS_VERSION
            | MEETLING_VERSION
            | SIP_VERSION
            | SIP_TRANSPORT_VERSION
            | SWITCH_VERSION
    )
}

const BAD_MEETLING: Error = Error::InvalidInput("Relay-Konfiguration: ungültige Meetling-Adresse");

/// Homeserver aus der Konfiguration: vollständige HTTPS-Adresse ohne Pfad.
fn homeserver(s: &str) -> Result<String> {
    crate::meetling::parse_base(s)
        .ok()
        .filter(|u| s.starts_with("https://") && u.path() == "/")
        .map(String::from)
        .ok_or(Error::InvalidInput(
            "Relay-Konfiguration: ungültiger Homeserver",
        ))
}

/// Liest und prüft die Antwort des Relays.
pub fn parse(data: &[u8]) -> Result<ClientConfig> {
    if data.len() > 256 * 1024 {
        return Err(Error::InvalidInput("Relay-Konfiguration ist zu groß"));
    }
    let raw: Raw = serde_json::from_slice(data)
        .map_err(|_| Error::InvalidInput("Relay-Konfiguration ist ungültig (smc-config.v1)"))?;
    if !is_config(raw.version) {
        return Err(Error::InvalidInput(
            "Relay-Konfiguration hat eine unbekannte Version",
        ));
    }
    let meetling = match raw.meetling {
        // Anders als bei der Eingabe von Hand muss das Schema dastehen.
        Some(m) if raw.version >= MEETLING_VERSION && m.url.starts_with("https://") => {
            Some(crate::meetling::parse_base(&m.url).map_err(|_| BAD_MEETLING)?)
        }
        Some(_) => return Err(BAD_MEETLING),
        None => None,
    };
    if raw.version < SWITCH_VERSION && (raw.phone.is_some() || raw.chat.is_some()) {
        return Err(Error::InvalidInput(
            "Relay-Konfiguration: phone und chat gibt es erst ab Version 8",
        ));
    }
    let phone = raw.phone.map(|p| p.enabled);
    let chat = match raw.chat {
        Some(c) => Some(ManagedChat {
            enabled: c.enabled,
            homeserver: c.homeserver.as_deref().map(homeserver).transpose()?,
        }),
        None => None,
    };
    if raw.accounts.is_empty()
        && raw.dav.is_empty()
        && meetling.is_none()
        && raw.sip.is_none()
        && phone.is_none()
        && chat.is_none()
    {
        return Err(Error::InvalidInput("Relay-Konfiguration ist leer"));
    }
    if raw.accounts.len() > MAX_ENTRIES || raw.dav.len() > MAX_ENTRIES {
        return Err(Error::InvalidInput(
            "Relay-Konfiguration hat zu viele Einträge",
        ));
    }
    let mut seen = Vec::new();
    let mut accounts = Vec::new();
    for a in raw.accounts {
        check_id(&a.id, &mut seen)?;
        check_password(&a.password.0)?;
        let account = NewAccount {
            name: a.name,
            email: a.email,
            username: a.username,
            imap: server(a.imap)?,
            smtp: server(a.smtp)?,
        }
        .validate()?;
        let aliases = check_aliases(raw.version, &account.email, a.aliases)?;
        accounts.push(ManagedAccount {
            id: a.id,
            account,
            password: a.password.0,
            aliases,
        });
    }
    let mut dav = Vec::new();
    for d in raw.dav {
        check_id(&d.id, &mut seen)?;
        check_password(&d.password.0)?;
        crate::dav::store::validate(&d.name, &d.username)?;
        let url = crate::dav::client::parse_base(&d.url)?;
        dav.push(ManagedDav {
            id: d.id,
            name: d.name.trim().to_owned(),
            url,
            username: d.username.trim().to_owned(),
            password: d.password.0,
        });
    }
    let sip = match raw.sip {
        Some(_) if raw.version < SIP_VERSION => {
            return Err(Error::InvalidInput(
                "Relay-Konfiguration: sip gibt es erst ab Version 6",
            ));
        }
        Some(s)
            if raw.version < SIP_TRANSPORT_VERSION
                && (s.transport.is_some() || s.srtp.is_some()) =>
        {
            return Err(Error::InvalidInput(
                "Relay-Konfiguration: sip.transport und sip.srtp gibt es erst ab Version 7",
            ));
        }
        Some(s) => {
            check_password(&s.password.0)?;
            // Bis Version 6 gab es nur UDP.
            let transport = s
                .transport
                .unwrap_or(if raw.version < SIP_TRANSPORT_VERSION {
                    SipTransport::Udp
                } else {
                    SipTransport::Tls
                });
            let account = SipAccount {
                server: s.server,
                port: s.port.unwrap_or(transport.default_port()),
                transport,
                srtp: s.srtp.unwrap_or(false),
                domain: s.domain,
                username: s.username,
                auth_username: s.auth_username,
                display_name: s.display_name,
            }
            .validate()?;
            Some(ManagedSip {
                account,
                password: s.password.0,
            })
        }
        None => None,
    };
    Ok(ClientConfig {
        accounts,
        dav,
        meetling,
        sip,
        phone,
        chat,
    })
}

// ------------------------------------------------------------ Remote-Wipe

/// Schema-Version der Wipe-Anweisung (`smc-config.v2`).
pub const WIPE_VERSION: u32 = 2;

/// Umfang eines Remote-Wipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WipeScope {
    /// Nur die vom Relay bereitgestellten Mail- und DAV-Konten.
    Managed,
    /// Alle Konten, Relay-Token und der Tresor mit allen lokalen Daten.
    All,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWipeDetail {
    scope: WipeScope,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWipe {
    version: u32,
    wipe: RawWipeDetail,
}

#[derive(Deserialize)]
struct RawVersion {
    version: u32,
}

/// Antwort von `GET /v1/config`: Config oder Wipe-Anweisung.
#[derive(Debug)]
pub enum Fetched {
    Config(Box<ClientConfig>),
    /// Klartext-Anweisung (`smc-config.v2`, nur [`parse_any`]); aktuelle
    /// Clients führen sie nicht mehr aus (#184).
    Wipe(WipeScope),
    /// Versiegelte Anweisung mit Einmal-Kennung (#184, Relay #29).
    SealedWipe(WipeOrder),
}

/// Versiegelte Wipe-Anweisung: Umfang, Einmal-Kennung, Ausstellungszeit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WipeOrder {
    pub scope: WipeScope,
    /// 16–64 Zeichen `A-Z a-z 0-9 - _`; jede Kennung wird nur einmal
    /// ausgeführt (Protokoll in `fernloeschung.json`).
    pub id: String,
    /// Unix-Zeit in Sekunden (vom Betreiber beim Versiegeln gesetzt).
    pub issued: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSealedWipe {
    version: u32,
    wipe: RawWipeDetail,
    id: String,
    issued: i64,
}

/// Höchstens so weit in der Zukunft darf `issued` liegen (Uhrabweichung).
pub const WIPE_FUTURE_SKEW: i64 = 24 * 60 * 60;

fn valid_wipe_id(id: &str) -> bool {
    (16..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_sealed_wipe(plain: &[u8], now: i64) -> Result<WipeOrder> {
    let bad = || Error::InvalidInput("Wipe-Anweisung des Relays ist ungültig (smc-config.v2)");
    let w: RawSealedWipe = serde_json::from_slice(plain).map_err(|_| bad())?;
    if w.version != WIPE_VERSION || !valid_wipe_id(&w.id) || w.issued <= 0 {
        return Err(bad());
    }
    if w.issued > now + WIPE_FUTURE_SKEW {
        return Err(Error::InvalidInput(
            "Wipe-Anweisung des Relays liegt in der Zukunft",
        ));
    }
    Ok(WipeOrder {
        scope: w.wipe.scope,
        id: w.id,
        issued: w.issued,
    })
}

/// Liest die Antwort des Relays: Version 1 ist eine Config (`parse`),
/// Version 2 eine Wipe-Anweisung. Alles andere ist ein Fehler.
pub fn parse_any(data: &[u8]) -> Result<Fetched> {
    if data.len() > 256 * 1024 {
        return Err(Error::InvalidInput("Relay-Konfiguration ist zu groß"));
    }
    let v: RawVersion = serde_json::from_slice(data)
        .map_err(|_| Error::InvalidInput("Relay-Konfiguration ist ungültig (smc-config.v1)"))?;
    match v.version {
        v if is_config(v) => parse(data).map(|c| Fetched::Config(Box::new(c))),
        WIPE_VERSION => {
            let w: RawWipe = serde_json::from_slice(data).map_err(|_| {
                Error::InvalidInput("Wipe-Anweisung des Relays ist ungültig (smc-config.v2)")
            })?;
            debug_assert_eq!(w.version, WIPE_VERSION);
            Ok(Fetched::Wipe(w.wipe.scope))
        }
        _ => Err(Error::InvalidInput(
            "Relay-Konfiguration hat eine unbekannte Version",
        )),
    }
}

// ------------------------------------------- Verschlüsselte Config (#169)

/// Schema-Version der verschlüsselten Config (`smc-config.v4`, Relay #24).
pub const SEALED_VERSION: u32 = 4;
/// Schlüsselableitung und Chiffre.
pub const SEALED_ALG: &str = "hkdf-sha256+xchacha20poly1305";
const SEALED_INFO: &[u8] = b"smc-config.v4 key";
const SEALED_AAD: &[u8] = b"smc-config.v4";
const SEALED_SALT: usize = 32;
const SEALED_NONCE: usize = 24;
const SEALED_TAG: usize = 16;
const TOKEN_BYTES: usize = 32;
/// Höchstgröße der verschlüsselten Antwort (wie `relay::fetch_config`).
const MAX_SEALED: usize = 256 * 1024 + 16 * 1024;

/// Verschlüsselte Config (`smc-config.v4`): Der Relay liefert sie, kann sie
/// aber nicht lesen. Schlüssel = HKDF-SHA256(Token, salt,
/// "smc-config.v4 key"), Chiffre XChaCha20-Poly1305 mit AAD
/// "smc-config.v4". Unbekannte Felder oder Werte sind ein Fehler.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSealed {
    version: u32,
    encrypted: bool,
    alg: String,
    salt: String,
    nonce: String,
    ciphertext: String,
}

/// Entschlüsselt eine `smc-config.v4` mit dem Relay-Token. Gibt den
/// Klartext (eine Config nach `smc-config.v1`/`v3`) zurück.
pub fn open_sealed(data: &[u8], token: &str) -> Result<Zeroizing<Vec<u8>>> {
    use base64::Engine as _;
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    const BAD: Error =
        Error::InvalidInput("Verschlüsselte Relay-Konfiguration ist ungültig (smc-config.v4)");
    if data.len() > MAX_SEALED {
        return Err(Error::InvalidInput("Relay-Konfiguration ist zu groß"));
    }
    let raw: RawSealed = serde_json::from_slice(data).map_err(|_| BAD)?;
    if raw.version != SEALED_VERSION || !raw.encrypted || raw.alg != SEALED_ALG {
        return Err(BAD);
    }
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let salt = b64.decode(&raw.salt).map_err(|_| BAD)?;
    let nonce = b64.decode(&raw.nonce).map_err(|_| BAD)?;
    let ct = b64.decode(&raw.ciphertext).map_err(|_| BAD)?;
    if salt.len() != SEALED_SALT
        || nonce.len() != SEALED_NONCE
        || ct.len() <= SEALED_TAG
        || ct.len() > 256 * 1024 + SEALED_TAG
    {
        return Err(BAD);
    }
    let ikm = Zeroizing::new(
        b64.decode(token.trim())
            .map_err(|_| Error::InvalidInput("Relay-Token hat nicht das erwartete Format"))?,
    );
    if ikm.len() != TOKEN_BYTES {
        return Err(Error::InvalidInput(
            "Relay-Token hat nicht das erwartete Format",
        ));
    }
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(Some(&salt), &ikm)
        .expand(SEALED_INFO, key.as_mut())
        .map_err(|_| BAD)?;
    let cipher =
        chacha20poly1305::XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(key.as_ref()));
    let plain = cipher
        .decrypt(
            chacha20poly1305::XNonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: SEALED_AAD,
            },
        )
        .map_err(|_| {
            Error::InvalidInput(
                "Relay-Konfiguration lässt sich mit diesem Token nicht entschlüsseln",
            )
        })?;
    Ok(Zeroizing::new(plain))
}

/// Liest die Antwort des Relays mit dem Token. Nur `smc-config.v4` wird
/// angenommen (#184, Entscheidung Andreas 2026-12-20): Klartext-Configs
/// (v1/v3) und Klartext-Wipe (v2) sind abgelehnt, damit ein Relay oder
/// TLS-Endpunkt nicht auf ungeschützte Formate zurückfallen kann. Der
/// entschlüsselte Inhalt ist eine Config (v1/v3) oder eine Wipe-Anweisung
/// mit Einmal-Kennung ([`WipeOrder`]).
pub fn parse_fetched(data: &[u8], token: &str) -> Result<Fetched> {
    parse_fetched_at(data, token, now_unix())
}

/// Wie [`parse_fetched`] mit vorgegebener Zeit (Tests).
pub fn parse_fetched_at(data: &[u8], token: &str, now: i64) -> Result<Fetched> {
    if data.len() > MAX_SEALED {
        return Err(Error::InvalidInput("Relay-Konfiguration ist zu groß"));
    }
    let v: RawVersion = serde_json::from_slice(data)
        .map_err(|_| Error::InvalidInput("Relay-Konfiguration ist ungültig (smc-config.v1)"))?;
    if v.version != SEALED_VERSION {
        return Err(Error::InvalidInput(
            "Der Relay liefert die Konfiguration unverschlüsselt; angenommen wird nur smc-config.v4",
        ));
    }
    let plain = open_sealed(data, token)?;
    let inner: RawVersion = serde_json::from_slice(&plain)
        .map_err(|_| Error::InvalidInput("Relay-Konfiguration ist ungültig (smc-config.v1)"))?;
    match inner.version {
        v if is_config(v) => parse(&plain).map(|c| Fetched::Config(Box::new(c))),
        WIPE_VERSION => parse_sealed_wipe(&plain, now).map(Fetched::SealedWipe),
        _ => Err(Error::InvalidInput(
            "Verschlüsselte Relay-Konfiguration enthält keine Config",
        )),
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Ist die Antwort verschlüsselt (`smc-config.v4`)?
pub fn is_sealed(data: &[u8]) -> bool {
    serde_json::from_slice::<RawVersion>(data).is_ok_and(|v| v.version == SEALED_VERSION)
}

/// Lokale Kennungen der zu löschenden Mail- und DAV-Konten.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WipeTargets {
    pub accounts: Vec<String>,
    pub dav: Vec<String>,
    /// SIP-Zugang des Telefons.
    pub sip: bool,
    /// Bei `managed`: vorgegebene Meetling-Adresse samt Anmeldung.
    pub meetling: bool,
    /// Bei `managed`: vorgegebene Schalter für Telefon und Chat.
    pub switches: bool,
}

impl WipeTargets {
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
            && self.dav.is_empty()
            && !self.meetling
            && !self.sip
            && !self.switches
    }
}

/// Was ein Wipe im Umfang `scope` löscht. `managed`: nur die Zuordnungen,
/// deren lokale Konten noch bestehen; `all`: alle Mail- und DAV-Konten
/// (ohne das Konto für Daten nur auf diesem Gerät, das mit dem Tresor geht).
pub fn wipe_targets(conn: &Connection, scope: WipeScope) -> Result<WipeTargets> {
    let all_acc: Vec<String> = crate::account::list(conn)?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let all_dav: Vec<String> = crate::dav::store::list_accounts(conn)?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let sip = crate::sip::account(conn)?.is_some();
    Ok(match scope {
        WipeScope::All => WipeTargets {
            accounts: all_acc,
            dav: all_dav,
            sip,
            // `all` entfernt die Anmeldung immer (siehe Ausführung).
            meetling: false,
            switches: false,
        },
        WipeScope::Managed => {
            let m = managed(conn)?;
            WipeTargets {
                accounts: m
                    .accounts
                    .values()
                    .filter(|id| all_acc.contains(id))
                    .cloned()
                    .collect(),
                dav: m
                    .dav
                    .values()
                    .filter(|id| all_dav.contains(id))
                    .cloned()
                    .collect(),
                sip: sip && m.sip,
                meetling: m.meetling.is_some(),
                switches: m.phone.is_some() || m.chat.is_some(),
            }
        }
    })
}

/// Entfernt Zuordnungen, deren lokale Konten nicht mehr bestehen (nach
/// einem Wipe). Gibt zurück, wie viele entfernt wurden.
pub fn prune_managed(conn: &Connection) -> Result<usize> {
    let mut m = managed(conn)?;
    let acc: Vec<String> = crate::account::list(conn)?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let dav: Vec<String> = crate::dav::store::list_accounts(conn)?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let before = m.count();
    m.accounts.retain(|_, v| acc.contains(v));
    m.dav.retain(|_, v| dav.contains(v));
    m.sip &= crate::sip::account(conn)?.is_some();
    let removed = before - m.count();
    if removed > 0 {
        save_managed(conn, &m)?;
    }
    Ok(removed)
}

/// Eintrag im Wipe-Protokoll (`fernloeschung.json` im Konfigurationsordner,
/// außerhalb des Tresors, damit er ein `all` überdauert). Nur Zeitpunkt,
/// Umfang und Anzahlen, nie Namen, Adressen oder Inhalte.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WipeRecord {
    /// Unix-Zeit in Sekunden.
    pub at: i64,
    pub scope: WipeScope,
    pub accounts: u32,
    pub dav: u32,
    /// Konten, die nicht gelöscht werden konnten.
    pub failed: u32,
}

/// Eintrag im Wipe-Protokoll mit den Angaben ab #184 (gleiche Datei; ältere
/// Einträge ohne die neuen Felder bleiben lesbar).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WipeEntry {
    #[serde(flatten)]
    pub record: WipeRecord,
    /// Einmal-Kennung der Anweisung; fehlt bei älteren Einträgen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Nicht ausgeführt wegen der früheren lokalen Obergrenze (#184; seit
    /// #186 nie mehr gesetzt, nur ältere Einträge).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
    /// Alles erledigt (Konten, Token, Tresor). Fehlt bei älteren Einträgen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
}

/// Wurde die Anweisung `id` schon ausgeführt oder abgelehnt (Replay)?
pub fn wipe_seen(path: &std::path::Path, id: &str) -> bool {
    wipe_entries(path)
        .iter()
        .any(|r| r.id.as_deref() == Some(id))
}

/// Früherer Schlüssel der lokalen Wipe-Obergrenze (#184). Seit #186 legt
/// allein das Relay den Umfang fest; ein gespeicherter Wert wird entfernt.
const LEGACY_SETTING_WIPE_LIMIT: &str = "relay.wipe_limit";

/// Entfernt eine früher gespeicherte lokale Obergrenze (#186).
pub fn clear_wipe_limit(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM settings WHERE key = ?1",
        [LEGACY_SETTING_WIPE_LIMIT],
    )?;
    Ok(())
}

/// Höchstzahl der Einträge im Wipe-Protokoll.
pub const WIPE_LOG_MAX: usize = 20;
const WIPE_LOG_BYTES: u64 = 16 * 1024;

/// Liest das Wipe-Protokoll (neueste zuerst). Fehlend oder unlesbar: leer.
pub fn wipe_log(path: &std::path::Path) -> Vec<WipeRecord> {
    wipe_entries(path).into_iter().map(|e| e.record).collect()
}

/// Protokoll mit allen Angaben (neueste zuerst).
pub fn wipe_entries(path: &std::path::Path) -> Vec<WipeEntry> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Vec::new();
    };
    if meta.len() > WIPE_LOG_BYTES {
        return Vec::new();
    }
    std::fs::read(path)
        .ok()
        .and_then(|d| serde_json::from_slice::<Vec<WipeEntry>>(&d).ok())
        .map(|mut v| {
            v.truncate(WIPE_LOG_MAX);
            v
        })
        .unwrap_or_default()
}

pub fn append_wipe_log(path: &std::path::Path, r: WipeRecord) -> std::io::Result<()> {
    append_wipe_entry(
        path,
        WipeEntry {
            record: r,
            id: None,
            refused: false,
            complete: None,
        },
    )
}

/// Neuer Eintrag oben; gibt es schon einen mit derselben Kennung (begonnen
/// → Ergebnis), wird dieser ersetzt.
pub fn append_wipe_entry(path: &std::path::Path, r: WipeEntry) -> std::io::Result<()> {
    let mut v = wipe_entries(path);
    if let Some(id) = &r.id {
        v.retain(|e| e.id.as_ref() != Some(id));
    }
    v.insert(0, r);
    v.truncate(WIPE_LOG_MAX);
    let data = serde_json::to_vec_pretty(&v).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

// ------------------------------------------------------- Verwaltete Einträge

/// Zuordnung Relay-`id` → lokale Kennung (Mailkonto bzw. DAV-Konto).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Managed {
    #[serde(default)]
    pub accounts: BTreeMap<String, String>,
    #[serde(default)]
    pub dav: BTreeMap<String, String>,
    /// Der SIP-Zugang stammt vom Relay (höchstens einer).
    #[serde(default)]
    pub sip: bool,
    /// Vorgegebene Meetling-Installation: eine andere ist nicht erlaubt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meetling: Option<String>,
    /// Telefon anzeigen: vorgegeben und nicht änderbar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<bool>,
    /// Chat anzeigen und Homeserver: vorgegeben und nicht änderbar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ManagedChat>,
}

impl Managed {
    /// Anzahl der verwalteten Einträge.
    pub fn count(&self) -> usize {
        self.accounts.len() + self.dav.len() + usize::from(self.sip)
    }
    pub fn has_account(&self, id: &str) -> bool {
        self.accounts.values().any(|v| v == id)
    }
    pub fn has_dav(&self, id: &str) -> bool {
        self.dav.values().any(|v| v == id)
    }
}

pub fn managed(conn: &Connection) -> Result<Managed> {
    let v: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [MANAGED_KEY],
            |r| r.get(0),
        )
        .optional()?;
    // Unlesbar: lieber alles als verwaltet behandeln wäre falsch (nichts
    // bekannt); leer zurückgeben, die Einträge bleiben dann bearbeitbar.
    Ok(v.and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

pub fn save_managed(conn: &Connection, m: &Managed) -> Result<()> {
    let v =
        serde_json::to_string(m).map_err(|_| Error::InvalidInput("Speichern fehlgeschlagen"))?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![MANAGED_KEY, v],
    )?;
    Ok(())
}

/// Vorgegebene Meetling-Installation. Ist der gespeicherte Wert unlesbar,
/// ein Fehler: Die Vorgabe wird nie still gelockert.
pub fn managed_meetling(conn: &Connection) -> Result<Option<url::Url>> {
    managed(conn)?
        .meetling
        .map(|u| crate::meetling::parse_base(&u))
        .transpose()
}

/// Gespeicherte Meetling-Anmeldung, sofern sie zur Vorgabe passt.
pub fn meetling_account(conn: &Connection) -> Result<Option<crate::meetling::Account>> {
    let fixed = managed_meetling(conn)?;
    Ok(crate::meetling::account(conn)?
        .filter(|a| fixed.is_none_or(|f| a.base().is_ok_and(|b| b == f))))
}

/// Hebt die Vorgabe auf (Remote-Wipe der bereitgestellten Einträge).
pub fn release_meetling(conn: &Connection) -> Result<()> {
    let mut m = managed(conn)?;
    m.meetling = None;
    save_managed(conn, &m)
}

/// Hebt die Vorgaben für Telefon und Chat auf; die Schalter bleiben, wie sie
/// sind.
pub fn release_switches(conn: &Connection) -> Result<()> {
    let mut m = managed(conn)?;
    m.phone = None;
    m.chat = None;
    save_managed(conn, &m)
}

/// Installation für eine Anmeldung: Eine Vorgabe vom Relay gilt immer; eine
/// andere Eingabe ist ein Fehler.
pub fn meetling_base(conn: &Connection, input: &str) -> Result<url::Url> {
    let Some(fixed) = managed_meetling(conn)? else {
        return crate::meetling::parse_base(input);
    };
    if input.trim().is_empty() || crate::meetling::parse_base(input).is_ok_and(|u| u == fixed) {
        return Ok(fixed);
    }
    Err(Error::InvalidInput(
        "Die Meetling-Adresse ist vom Relay vorgegeben und lässt sich nicht ändern",
    ))
}

/// Fehler für Änderungen an vom Relay eingerichteten Einträgen.
pub fn ensure_not_managed_account(conn: &Connection, id: &str) -> Result<()> {
    if managed(conn)?.has_account(id) {
        return Err(Error::InvalidInput(
            "Vom Relay eingerichtet: Dieses Konto kann nicht geändert oder gelöscht werden",
        ));
    }
    Ok(())
}

pub fn ensure_not_managed_dav(conn: &Connection, id: &str) -> Result<()> {
    if managed(conn)?.has_dav(id) {
        return Err(Error::InvalidInput(
            "Vom Relay eingerichtet: Dieses Konto kann nicht geändert oder gelöscht werden",
        ));
    }
    Ok(())
}

pub fn ensure_not_managed_sip(conn: &Connection) -> Result<()> {
    if managed(conn)?.sip {
        return Err(Error::InvalidInput(
            "Vom Relay eingerichtet: Der SIP-Zugang kann nicht geändert oder gelöscht werden",
        ));
    }
    Ok(())
}

pub fn ensure_not_managed_chat(conn: &Connection) -> Result<()> {
    if managed(conn)?.chat.is_some() {
        return Err(Error::InvalidInput(
            "Vom Relay vorgegeben: Der Chat lässt sich hier nicht ein- oder ausschalten",
        ));
    }
    Ok(())
}

pub fn ensure_not_managed_phone(conn: &Connection) -> Result<()> {
    if managed(conn)?.phone.is_some() {
        return Err(Error::InvalidInput(
            "Vom Relay vorgegeben: Das Telefon lässt sich hier nicht ein- oder ausschalten",
        ));
    }
    Ok(())
}

// ------------------------------------------------------------- Vorschau

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAccount {
    pub id: String,
    pub name: String,
    pub email: String,
    pub imap: String,
    pub smtp: String,
    /// Aliase (Adressen), schreibgeschützt übernommen (#152).
    pub aliases: Vec<String>,
    /// Schon vom Relay eingerichtet (wird aktualisiert).
    pub exists: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDav {
    pub id: String,
    pub name: String,
    pub url: String,
    pub exists: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSip {
    pub server: String,
    pub transport: SipTransport,
    pub srtp: bool,
    pub username: String,
    pub exists: bool,
}

/// Was angewendet würde, ohne Passwörter.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub accounts: Vec<PreviewAccount>,
    pub dav: Vec<PreviewDav>,
    pub sip: Option<PreviewSip>,
    /// Vorgegebene Meetling-Adresse.
    pub meetling: Option<String>,
    /// Telefon anzeigen oder ausblenden.
    pub phone: Option<bool>,
    pub chat: Option<ManagedChat>,
    /// Bisher vom Relay eingerichtet, aber nicht mehr enthalten (werden
    /// wieder normal bearbeitbar, nichts wird gelöscht).
    pub released: usize,
}

pub fn preview(cfg: &ClientConfig, m: &Managed) -> Preview {
    let srv = |s: &Server| format!("{}:{}", s.host, s.port);
    let released = m
        .accounts
        .keys()
        .filter(|k| !cfg.accounts.iter().any(|a| &a.id == *k))
        .count()
        + m.dav
            .keys()
            .filter(|k| !cfg.dav.iter().any(|d| &d.id == *k))
            .count()
        + usize::from(m.sip && cfg.sip.is_none())
        + usize::from(m.meetling.is_some() && cfg.meetling.is_none())
        + usize::from(m.phone.is_some() && cfg.phone.is_none())
        + usize::from(m.chat.is_some() && cfg.chat.is_none());
    Preview {
        accounts: cfg
            .accounts
            .iter()
            .map(|a| PreviewAccount {
                id: a.id.clone(),
                name: a.account.name.clone(),
                email: a.account.email.clone(),
                imap: srv(&a.account.imap),
                smtp: srv(&a.account.smtp),
                aliases: a.aliases.iter().map(|(e, _)| e.clone()).collect(),
                exists: m.accounts.contains_key(&a.id),
            })
            .collect(),
        dav: cfg
            .dav
            .iter()
            .map(|d| PreviewDav {
                id: d.id.clone(),
                name: d.name.clone(),
                url: d.url.to_string(),
                exists: m.dav.contains_key(&d.id),
            })
            .collect(),
        sip: cfg.sip.as_ref().map(|s| PreviewSip {
            server: format!("{}:{}", s.account.server, s.account.port),
            transport: s.account.transport,
            srtp: s.account.srtp,
            username: s.account.username.clone(),
            exists: m.sip,
        }),
        meetling: cfg.meetling.as_ref().map(url::Url::to_string),
        phone: cfg.phone,
        chat: cfg.chat.clone(),
        released,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(extra: &str) -> String {
        format!(
            r#"{{"version":1,{extra}"accounts":[{{"id":"a-mail","name":"Alice","email":"alice@example.org","username":"alice","password":"pw-1",
 "imap":{{"host":"imap.example.org","port":993,"security":"tls"}},"smtp":{{"host":"smtp.example.org","port":587,"security":"starttls"}}}}],
 "dav":[{{"id":"a-dav","name":"Kalender","url":"https://dav.example.org/","username":"alice","password":"pw-2"}}]}}"#
        )
    }

    #[test]
    fn gueltig_und_vorschau_ohne_passwort() {
        let c = parse(json("").as_bytes()).unwrap();
        assert_eq!(c.accounts.len(), 1);
        assert_eq!(c.accounts[0].account.smtp.security, Security::StartTls);
        assert_eq!(c.dav[0].url.as_str(), "https://dav.example.org/");
        let mut m = Managed::default();
        m.dav.insert("a-dav".into(), "d1".into());
        m.accounts.insert("alt".into(), "x".into());
        let p = preview(&c, &m);
        assert!(!p.accounts[0].exists && p.dav[0].exists);
        assert_eq!(p.released, 1);
        let s = serde_json::to_string(&p).unwrap();
        assert!(!s.contains("pw-1") && !s.contains("pw-2"));
        assert!(!format!("{c:?}").contains("pw-"));
    }

    #[test]
    fn ungueltig() {
        let base = json("");
        for (alt, neu) in [
            (r#""version":1"#, r#""version":2"#),
            (r#""version":1,"#, r#""version":1,"x":1,"#),
            ("a-dav", "a-mail"),
            ("a-mail", "A Mail"),
            ("\"tls\"", "\"none\""),
            ("https://dav.example.org/", "http://dav.example.org/"),
            ("alice@example.org", "alice"),
            ("\"pw-1\"", "\"\""),
            ("imap.example.org", "imap example.org"),
        ] {
            let data = base.replacen(alt, neu, 1);
            assert!(parse(data.as_bytes()).is_err(), "{alt} -> {neu}");
        }
        assert!(parse(br#"{"version":1}"#).is_err());
        assert!(parse(br#"{"version":5}"#).is_err());
        assert!(parse(b"kein json").is_err());
    }

    #[test]
    fn sip_verbindung_ab_version_7() {
        let v7 = |extra: &str| {
            let s = format!(
                r#"{{"version":7,"sip":{{"server":"sip.example.org",{extra}"username":"200","password":"pw-3"}}}}"#
            );
            parse(s.as_bytes()).map(|c| c.sip.unwrap().account)
        };
        for (extra, transport, srtp, port) in [
            ("", SipTransport::Tls, false, 5061),
            (r#""srtp":true,"#, SipTransport::Tls, true, 5061),
            (r#""transport":"udp","#, SipTransport::Udp, false, 5060),
            (r#""transport":"tcp","#, SipTransport::Tcp, false, 5060),
            (r#""transport":"tls","#, SipTransport::Tls, false, 5061),
            (
                r#""transport":"tls","srtp":true,"#,
                SipTransport::Tls,
                true,
                5061,
            ),
            (
                r#""transport":"tls","port":443,"#,
                SipTransport::Tls,
                false,
                443,
            ),
        ] {
            let a = v7(extra).unwrap();
            assert_eq!((a.transport, a.srtp, a.port), (transport, srtp, port));
        }
        for extra in [
            r#""transport":"udp","srtp":true,"#,
            r#""transport":"tcp","srtp":true,"#,
            r#""transport":"TLS","#,
            r#""transport":"ws","#,
            r#""srtp":"ja","#,
            r#""verify":false,"#,
        ] {
            assert!(v7(extra).is_err(), "{extra}");
        }
        // Aliase und Meetling bleiben in Version 7 möglich.
        let c = json("").replacen("\"version\":1", "\"version\":7", 1);
        let c = c.replacen(
            "\"username\"",
            r#""aliases":[{"email":"info@example.org"}],"username""#,
            1,
        );
        assert_eq!(parse(c.as_bytes()).unwrap().accounts[0].aliases.len(), 1);
    }

    #[test]
    fn sip_ab_version_6() {
        let sip = r#"{"version":6,"sip":{"server":"sip.example.org","username":"200","password":"pw-3"}}"#;
        let c = parse(sip.as_bytes()).unwrap();
        let s = c.sip.as_ref().unwrap();
        assert_eq!((s.account.port, s.password.as_str()), (5060, "pw-3"));
        assert_eq!(s.account.transport, SipTransport::Udp);
        let mut m = Managed::default();
        let p = preview(&c, &m);
        assert_eq!(p.sip.as_ref().unwrap().server, "sip.example.org:5060");
        assert!(!serde_json::to_string(&p).unwrap().contains("pw-3"));
        assert!(!format!("{c:?}").contains("pw-3"));
        // Nicht mehr geliefert: wird freigegeben.
        m.sip = true;
        assert_eq!(
            preview(&parse(json("").as_bytes()).unwrap(), &m).released,
            1
        );
        for (alt, neu) in [
            ("\"version\":6", "\"version\":3"),
            ("\"version\":6", "\"version\":9"),
            ("\"username\"", "\"transport\":\"tls\",\"username\""),
            ("\"username\"", "\"srtp\":false,\"username\""),
            ("\"200\"", "\"200@evil.test\""),
            ("\"pw-3\"", "\"\""),
            ("\"username\"", "\"port\":0,\"username\""),
            ("\"username\"", "\"proxy\":\"x\",\"username\""),
            ("sip.example.org", "sip example"),
        ] {
            assert!(
                parse(sip.replacen(alt, neu, 1).as_bytes()).is_err(),
                "{neu}"
            );
        }
        // Version 6 mit Konten samt Aliasen bleibt möglich.
        let v6 = json("").replacen("\"version\":1", "\"version\":6", 1);
        assert!(parse(v6.as_bytes()).unwrap().sip.is_none());
        // Version 6 schließt die Meetling-Vorgabe aus Version 5 ein.
        let both = sip.replacen(
            "\"sip\"",
            r#""meetling":{"url":"https://meet.example.org/"},"sip""#,
            1,
        );
        let c = parse(both.as_bytes()).unwrap();
        assert!(c.sip.is_some() && c.meetling.is_some());
        // Ältere Zuordnungen ohne `sip` bleiben lesbar.
        assert!(!serde_json::from_str::<Managed>("{}").unwrap().sip);
    }

    #[test]
    fn schalter_ab_version_8() {
        let mit = |v: u32, s: &str| parse(format!(r#"{{"version":{v},{s}}}"#).as_bytes());
        let c = mit(
            8,
            r#""phone":{"enabled":false},"chat":{"enabled":true,"homeserver":"https://matrix.example.org"}"#,
        )
        .unwrap();
        assert_eq!(c.phone, Some(false));
        let chat = c.chat.clone().unwrap();
        assert!(chat.enabled);
        assert_eq!(
            chat.homeserver.as_deref(),
            Some("https://matrix.example.org/")
        );
        // Vorschau, Freigabe und Speichern im Tresor.
        let m = Managed {
            phone: c.phone,
            chat: c.chat.clone(),
            ..Managed::default()
        };
        let p = preview(&c, &m);
        assert_eq!(
            (p.phone, p.chat.as_ref(), p.released),
            (Some(false), Some(&chat), 0)
        );
        assert_eq!(
            preview(&parse(json("").as_bytes()).unwrap(), &m).released,
            2
        );
        let s = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<Managed>(&s).unwrap(), m);
        // Ältere Zuordnungen bleiben lesbar und geben nichts vor.
        let alt: Managed = serde_json::from_str("{}").unwrap();
        assert!(alt.phone.is_none() && alt.chat.is_none());

        // Vorgegeben ist der Schalter fest, nach der Freigabe wieder frei.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        ensure_not_managed_phone(&conn).unwrap();
        ensure_not_managed_chat(&conn).unwrap();
        save_managed(&conn, &m).unwrap();
        assert!(ensure_not_managed_phone(&conn).is_err());
        assert!(ensure_not_managed_chat(&conn).is_err());
        release_switches(&conn).unwrap();
        ensure_not_managed_phone(&conn).unwrap();
        ensure_not_managed_chat(&conn).unwrap();
        assert_eq!(managed(&conn).unwrap(), Managed::default());

        // Einzeln und ohne Homeserver gültig.
        assert!(
            mit(8, r#""chat":{"enabled":true}"#)
                .unwrap()
                .chat
                .unwrap()
                .homeserver
                .is_none()
        );
        assert!(mit(8, r#""phone":{"enabled":true}"#).is_ok());
        assert!(mit(8, r#""phone":null,"chat":null"#).is_err(), "leer");
        for v in [1, 3, 5, 6, 7, 9] {
            assert!(mit(v, r#""phone":{"enabled":true}"#).is_err(), "{v}");
            assert!(mit(v, r#""chat":{"enabled":true}"#).is_err(), "{v}");
        }
        for bad in [
            r#""phone":{}"#,
            r#""phone":true"#,
            r#""phone":{"enabled":"ja"}"#,
            r#""phone":{"enabled":true,"x":1}"#,
            r#""chat":{"homeserver":"https://matrix.example.org"}"#,
            r#""chat":{"enabled":true,"token":"x"}"#,
            r#""chat":{"enabled":true,"homeserver":""}"#,
            r#""chat":{"enabled":true,"homeserver":"matrix.example.org"}"#,
            r#""chat":{"enabled":true,"homeserver":"http://matrix.example.org"}"#,
            r#""chat":{"enabled":true,"homeserver":"https://a:b@matrix.example.org"}"#,
            r#""chat":{"enabled":true,"homeserver":"https://matrix.example.org/pfad"}"#,
            r#""chat":{"enabled":true,"homeserver":"https://matrix.example.org/?x=1"}"#,
        ] {
            assert!(mit(8, bad).is_err(), "{bad}");
        }
        // Version 8 enthält alles aus Version 7.
        let sip = r#""sip":{"server":"sip.example.org","username":"200","password":"pw-3"}"#;
        assert_eq!(mit(8, sip).unwrap().sip.unwrap().account.port, 5061);
    }

    #[test]
    fn meetling_adresse_nur_ab_version_5() {
        let mit = |v: u32, m: &str| {
            parse(
                json(&format!(r#""meetling":{m},"#))
                    .replacen(r#""version":1"#, &format!(r#""version":{v}"#), 1)
                    .as_bytes(),
            )
        };
        let gut = r#"{"url":"https://meet.example.org"}"#;
        let c = mit(5, gut).unwrap();
        assert_eq!(
            c.meetling.as_ref().unwrap().as_str(),
            "https://meet.example.org/"
        );
        assert_eq!(
            preview(&c, &Managed::default()).meetling.as_deref(),
            Some("https://meet.example.org/")
        );
        // Allein, ohne Konten; ohne Vorgabe weiter gültig.
        let nur = format!(r#"{{"version":5,"meetling":{gut}}}"#);
        assert!(parse(nur.as_bytes()).is_ok());
        assert!(mit(5, "null").unwrap().meetling.is_none());
        assert!(mit(1, gut).is_err() && mit(3, gut).is_err());
        for bad in [
            "{}",
            r#"{"url":"http://meet.example.org/"}"#,
            r#"{"url":"meet.example.org"}"#,
            r#"{"url":"https://a:b@meet.example.org/"}"#,
            r#"{"url":"https://meet.example.org/?x=1"}"#,
            r#"{"url":"https://meet.example.org/","token":"x"}"#,
        ] {
            assert!(mit(5, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn vorgegebene_meetling_adresse_ist_fest() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        // Ohne Vorgabe zählt die Eingabe.
        assert_eq!(
            meetling_base(&conn, "frei.example.org").unwrap().as_str(),
            "https://frei.example.org/"
        );
        let mut m = Managed {
            meetling: Some("https://meet.example.org/".into()),
            ..Managed::default()
        };
        save_managed(&conn, &m).unwrap();
        for ok in ["", "meet.example.org", "https://meet.example.org/"] {
            assert_eq!(
                meetling_base(&conn, ok).unwrap().as_str(),
                "https://meet.example.org/"
            );
        }
        for bad in [
            "frei.example.org",
            "https://meet.example.org:8443/",
            "https://meet.example.org/pfad",
            "http://meet.example.org/",
        ] {
            assert!(meetling_base(&conn, bad).is_err(), "{bad}");
        }
        // Eine Anmeldung bei einer anderen Installation zählt nicht.
        let acc = |url: &str| crate::meetling::Account {
            url: url.into(),
            name: "Erika".into(),
        };
        crate::meetling::set_account(&conn, Some(&acc("https://frei.example.org/"))).unwrap();
        assert!(meetling_account(&conn).unwrap().is_none());
        crate::meetling::set_account(&conn, Some(&acc("https://meet.example.org/"))).unwrap();
        assert!(meetling_account(&conn).unwrap().is_some());
        // Remote-Wipe der bereitgestellten Einträge schließt sie ein.
        release_meetling(&conn).unwrap();
        assert!(managed_meetling(&conn).unwrap().is_none());
        // Defekter Wert: Fehler statt freier Wahl.
        m.meetling = Some("kaputt://".into());
        save_managed(&conn, &m).unwrap();
        assert!(meetling_base(&conn, "frei.example.org").is_err());
        // Freigegeben: wieder wählbar.
        save_managed(&conn, &Managed::default()).unwrap();
        assert!(meetling_base(&conn, "frei.example.org").is_ok());
    }
}
