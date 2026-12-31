//! Einstellungen und Daten des SIP-Telefons: Zugang, Rufnummern, Kontakte
//! mit Telefonnummer und Anrufliste. Gesprochen wird in `crates/telefon`.
//!
//! Zugang (ohne Passwort) und Anrufliste liegen im Tresor, das Passwort im
//! Schlüsselbund ([`crate::credentials::CredentialKey::sip`]).

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::account::validate_host;
use crate::dav::ical;
use crate::error::{Error, Result};
use crate::store::{get_setting, set_setting};

const KEY: &str = "sip.account";
const HISTORY_KEY: &str = "sip.history";
/// Zeit des neuesten Anrufs, als die Anrufliste zuletzt angesehen wurde.
const SEEN_KEY: &str = "sip.history_seen";
const E2E_KEY: &str = "phone.e2e";
/// Höchstzahl der Einträge in der Anrufliste.
pub const HISTORY_MAX: usize = 200;
/// Standardport für SIP über UDP und TCP.
pub const DEFAULT_PORT: u16 = 5060;
/// Standardport für SIP über TLS.
pub const TLS_PORT: u16 = 5061;
/// Landesvorwahl für Nummern, die mit einer 0 beginnen.
const COUNTRY: &str = "49";
const MAX_NUMBER: usize = 40;

// ------------------------------------------------------------------ Zugang

/// Verbindung zum SIP-Server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SipTransport {
    /// Gilt nur für ältere gespeicherte Zugänge ohne Angabe: Ihr Server
    /// muss kein TLS können. Neue Zugänge beginnen mit TLS.
    #[default]
    Udp,
    Tcp,
    /// Verschlüsselt, mit Zertifikatsprüfung.
    Tls,
}

impl SipTransport {
    pub fn default_port(self) -> u16 {
        match self {
            SipTransport::Tls => TLS_PORT,
            SipTransport::Udp | SipTransport::Tcp => DEFAULT_PORT,
        }
    }
}

/// Zugang beim SIP-Anbieter, ohne Passwort.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SipAccount {
    pub server: String,
    pub port: u16,
    #[serde(default)]
    pub transport: SipTransport,
    /// Nur verschlüsselte Gespräche (SRTP); setzt TLS voraus, weil der
    /// Schlüssel über die SIP-Verbindung ausgetauscht wird.
    #[serde(default)]
    pub srtp: bool,
    /// SIP-Domain, falls sie vom Server abweicht.
    #[serde(default)]
    pub domain: Option<String>,
    pub username: String,
    /// Benutzername der Anmeldung, falls er abweicht.
    #[serde(default)]
    pub auth_username: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

fn optional(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Benutzerteil einer SIP-Adresse: nur Zeichen ohne Sonderbedeutung.
fn valid_user(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+~*#".contains(&b))
}

impl SipAccount {
    /// Bereinigt und prüft die Angaben.
    pub fn validate(mut self) -> Result<SipAccount> {
        self.server = self.server.trim().to_ascii_lowercase();
        self.domain = optional(self.domain)
            .map(|d| d.to_ascii_lowercase())
            .filter(|d| *d != self.server);
        self.username = self.username.trim().to_owned();
        self.auth_username = optional(self.auth_username).filter(|u| *u != self.username);
        self.display_name = optional(self.display_name);
        validate_host(&self.server)?;
        if let Some(d) = &self.domain {
            validate_host(d).map_err(|_| Error::InvalidInput("SIP-Domain ist ungültig"))?;
        }
        if self.port == 0 {
            return Err(Error::InvalidInput("Port ist ungültig"));
        }
        if self.srtp && self.transport != SipTransport::Tls {
            return Err(Error::InvalidInput(
                "Verschlüsselte Gespräche (SRTP) gehen nur mit der Verbindungsart TLS",
            ));
        }
        if !valid_user(&self.username) {
            return Err(Error::InvalidInput(
                "SIP-Benutzername fehlt oder enthält ungültige Zeichen",
            ));
        }
        // Geht als Text in Anführungszeichen in die Anmeldung.
        let text = |s: &str| {
            s.chars().count() <= 100 && !s.chars().any(|c| c.is_control() || "\"\\<>".contains(c))
        };
        if !self.auth_username.as_deref().is_none_or(text) {
            return Err(Error::InvalidInput(
                "Benutzername für die Anmeldung ist ungültig",
            ));
        }
        if !self.display_name.as_deref().is_none_or(text) {
            return Err(Error::InvalidInput("Anzeigename ist ungültig"));
        }
        Ok(self)
    }
}

/// Prüft das SIP-Passwort.
pub fn check_password(p: &str) -> Result<()> {
    if p.is_empty() || p.len() > 1024 || p.chars().any(char::is_control) {
        return Err(Error::InvalidInput("SIP-Passwort fehlt oder ist ungültig"));
    }
    Ok(())
}

pub fn account(conn: &Connection) -> Result<Option<SipAccount>> {
    Ok(get_setting(conn, KEY)?
        .and_then(|v| serde_json::from_str::<SipAccount>(&v).ok())
        .and_then(|a| a.validate().ok()))
}

pub fn set_account(conn: &Connection, a: Option<&SipAccount>) -> Result<()> {
    match a {
        Some(a) => {
            let v = serde_json::to_string(a).map_err(|_| Error::Protocol)?;
            set_setting(conn, KEY, &v)
        }
        None => {
            conn.execute("DELETE FROM settings WHERE key = ?1", [KEY])?;
            Ok(())
        }
    }
}

// -------------------------------------------------------------- Rufnummern

/// Nummer zum Wählen: Trennzeichen entfernt, nur Ziffern, `*`, `#` und ein
/// führendes `+`. Buchstaben und alles andere sind ein Fehler.
pub fn dialable(input: &str) -> Result<String> {
    let bad = || Error::InvalidInput("Die Rufnummer ist ungültig");
    let s = input.trim();
    let s = s.strip_prefix("tel:").unwrap_or(s);
    // „+49 (0)30 …“: Die eingeklammerte Null wird mit Vorwahl nicht gewählt.
    let s = if s.starts_with('+') || s.starts_with("00") {
        s.replacen("(0)", "", 1)
    } else {
        s.to_owned()
    };
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '0'..='9' | '*' | '#' => out.push(c),
            '+' if out.is_empty() => out.push(c),
            ' ' | '\u{a0}' | '\u{202f}' | '-' | '\u{2010}'..='\u{2013}' | '/' | '.' | '(' | ')' => {
            }
            _ => return Err(bad()),
        }
    }
    if out.len() > MAX_NUMBER || !out.bytes().any(|b| b != b'+') {
        return Err(bad());
    }
    Ok(out)
}

/// Einheitliche Schreibweise zum Vergleichen: `+49…` statt `0…` und
/// `0049…`. Kurze interne Nummern bleiben, wie sie sind.
pub(crate) fn canonical(number: &str) -> Option<String> {
    let n = dialable(number).ok()?;
    Some(if n.starts_with('+') {
        n
    } else if let Some(r) = n.strip_prefix("00") {
        format!("+{r}")
    } else if let Some(r) = n.strip_prefix('0') {
        format!("+{COUNTRY}{r}")
    } else {
        n
    })
}

/// Bezeichnen beide Angaben denselben Anschluss? Manche Anbieter liefern
/// `49…` ohne `+`.
fn same_number(a: &str, b: &str) -> bool {
    match (canonical(a), canonical(b)) {
        (Some(a), Some(b)) => {
            let bare = |x: &str, y: &str| {
                x.strip_prefix('+')
                    .is_some_and(|x| x == y && y.starts_with(COUNTRY) && y.len() >= 8)
            };
            a == b || bare(&a, &b) || bare(&b, &a)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------- Kontakte

/// Kontakt mit mindestens einer wählbaren Telefonnummer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneContact {
    pub id: i64,
    pub name: String,
    pub phones: Vec<ical::Entry>,
    /// Kennung aus der vCard; bleibt beim Abgleich gleich.
    #[serde(skip)]
    uid: String,
}

/// Welche Adressbücher zählen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Books {
    /// Eingeblendete.
    Shown,
    /// Auch ausgeblendete, aber nicht die abgeschalteter Konten.
    Active,
    All,
}

fn load(conn: &Connection, books: Books) -> Result<Vec<PhoneContact>> {
    // Wie die Kontaktliste; vorgemerkt gelöschte zählen nicht.
    let mut st = conn.prepare(
        "SELECT i.id, i.raw
         FROM dav_items i JOIN dav_collections c ON c.id = i.collection_id
              JOIN dav_accounts a ON a.id = c.account_id
         WHERE c.kind = 'addressbook' AND (a.active = 1 OR ?2) AND (c.enabled = 1 OR ?1)
           AND (i.pending IS NULL OR i.pending <> 'delete')
           AND instr(upper(i.raw), 'TEL') > 0
         ORDER BY i.title COLLATE NOCASE, i.id",
    )?;
    let rows: Vec<(i64, String)> = st
        .query_map([books != Books::Shown, books == Books::All], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, raw)| {
            let c = ical::contact(&raw).ok()?;
            let phones: Vec<_> = c
                .phones
                .into_iter()
                .filter(|p| dialable(&p.value).is_ok())
                .collect();
            (!phones.is_empty()).then_some(PhoneContact {
                id,
                name: c.full_name,
                phones,
                uid: c.uid,
            })
        })
        .collect())
}

/// Kontakte mit Telefonnummer aus den eingeblendeten Adressbüchern.
pub fn contacts(conn: &Connection) -> Result<Vec<PhoneContact>> {
    load(conn, Books::Shown)
}

/// Namen zu Rufnummern (alle Adressbücher), in der Reihenfolge der Anfrage.
pub fn names(conn: &Connection, numbers: &[String]) -> Result<Vec<Option<String>>> {
    if numbers.iter().all(String::is_empty) {
        return Ok(vec![None; numbers.len()]);
    }
    let all = load(conn, Books::Active)?;
    Ok(numbers
        .iter()
        .map(|n| {
            all.iter()
                .find(|c| {
                    !c.name.trim().is_empty() && c.phones.iter().any(|p| same_number(&p.value, n))
                })
                .map(|c| c.name.clone())
        })
        .collect())
}

// ---------------------------------------------------- Ende-zu-Ende je Kontakt

/// UIDs der Kontakte, mit denen nur Ende-zu-Ende verschlüsselt gesprochen
/// wird. Nur lokal: Der Adressbuchserver erfährt davon nichts.
fn e2e_uids(conn: &Connection) -> Result<Vec<String>> {
    match get_setting(conn, E2E_KEY)? {
        None => Ok(Vec::new()),
        // Unlesbar ist ein Fehler: Sonst fiele der Schutz unbemerkt weg.
        Some(v) => serde_json::from_str(&v).map_err(|_| Error::Protocol),
    }
}

fn uid(conn: &Connection, item: i64) -> Result<String> {
    let raw: String = conn.query_row(
        "SELECT i.raw FROM dav_items i JOIN dav_collections c ON c.id = i.collection_id
         WHERE i.id = ?1 AND c.kind = 'addressbook'",
        [item],
        |r| r.get(0),
    )?;
    let u = ical::contact(&raw)?.uid;
    if u.is_empty() {
        return Err(Error::InvalidInput("Der Kontakt hat keine Kennung"));
    }
    Ok(u)
}

/// Verlangt der Kontakt Ende-zu-Ende-Verschlüsselung?
pub fn contact_e2e(conn: &Connection, item: i64) -> Result<bool> {
    let all = e2e_uids(conn)?;
    // Ohne Kennung lässt sie sich nicht einschalten.
    Ok(!all.is_empty() && uid(conn, item).is_ok_and(|u| all.contains(&u)))
}

pub fn set_contact_e2e(conn: &Connection, item: i64, on: bool) -> Result<()> {
    let (mut all, u) = (e2e_uids(conn)?, uid(conn, item)?);
    all.retain(|x| *x != u);
    if on {
        all.push(u);
    }
    let v = serde_json::to_string(&all).map_err(|_| Error::Protocol)?;
    set_setting(conn, E2E_KEY, &v)
}

/// Gehört die Rufnummer zu einem Kontakt, der Ende-zu-Ende verlangt?
pub fn wants_e2e(conn: &Connection, number: &str) -> Result<bool> {
    let all = e2e_uids(conn)?;
    if all.is_empty() || number.is_empty() {
        return Ok(false);
    }
    // Ein abgeschaltetes Adressbuch hebt den Schutz nicht auf.
    Ok(load(conn, Books::All)?
        .iter()
        .any(|c| all.contains(&c.uid) && c.phones.iter().any(|p| same_number(&p.value, number))))
}

// -------------------------------------------------------------- Anrufliste

/// Eintrag der Anrufliste.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub incoming: bool,
    /// Leer: unterdrückt.
    pub number: String,
    /// Name aus dem Netz, falls mitgeliefert.
    #[serde(default)]
    pub remote_name: Option<String>,
    pub at: i64,
    pub seconds: u32,
    /// Ergebnis, z. B. `answered` oder `missed`.
    pub outcome: String,
}

/// Anrufliste, neueste zuerst.
pub fn history(conn: &Connection) -> Result<Vec<HistoryEntry>> {
    Ok(get_setting(conn, HISTORY_KEY)?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

/// Nimmt Einträge auf; die ältesten fallen über [`HISTORY_MAX`] weg.
pub fn add_history(conn: &Connection, new: Vec<HistoryEntry>) -> Result<()> {
    let mut v = history(conn)?;
    v.extend(new);
    v.sort_by_key(|e| std::cmp::Reverse(e.at));
    v.truncate(HISTORY_MAX);
    let s = serde_json::to_string(&v).map_err(|_| Error::Protocol)?;
    set_setting(conn, HISTORY_KEY, &s)
}

/// Verpasste Anrufe, seit die Anrufliste zuletzt angesehen wurde. Beim ersten
/// Aufruf gelten die vorhandenen als gesehen.
pub fn missed(conn: &Connection) -> Result<usize> {
    let Some(seen) = get_setting(conn, SEEN_KEY)?.and_then(|v| v.parse::<i64>().ok()) else {
        mark_seen(conn)?;
        return Ok(0);
    };
    Ok(history(conn)?
        .iter()
        .filter(|e| e.incoming && e.outcome == "missed" && e.at > seen)
        .count())
}

/// Merkt, dass die Anrufliste bis zum neuesten Eintrag angesehen wurde.
pub fn mark_seen(conn: &Connection) -> Result<()> {
    let newest = history(conn)?.first().map_or(0, |e| e.at);
    set_setting(conn, SEEN_KEY, &newest.to_string())
}

pub fn clear_history(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM settings WHERE key = ?1", [HISTORY_KEY])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acc() -> SipAccount {
        SipAccount {
            server: " SIP.example.org ".into(),
            port: 5060,
            transport: SipTransport::Udp,
            srtp: false,
            domain: Some("sip.example.org".into()),
            username: "+4930123".into(),
            auth_username: Some(" ".into()),
            display_name: None,
        }
    }

    #[test]
    fn zugang_pruefen() {
        let a = acc().validate().unwrap();
        assert_eq!(a.server, "sip.example.org");
        assert_eq!((a.domain, a.auth_username), (None, None));
        type Change = fn(&mut SipAccount);
        let bad: [Change; 10] = [
            |a| a.srtp = true,
            |a| (a.srtp, a.transport) = (true, SipTransport::Tcp),
            |a| a.server = String::new(),
            |a| a.server = "sip.example.org;x".into(),
            |a| a.port = 0,
            |a| a.username = String::new(),
            |a| a.username = "alice@example.org".into(),
            |a| a.username = "a\r\nVia: x".into(),
            |a| a.auth_username = Some("a\"b".into()),
            |a| a.display_name = Some("a\nb".into()),
        ];
        for (i, f) in bad.iter().enumerate() {
            let mut a = acc();
            f(&mut a);
            assert!(a.validate().is_err(), "Fall {i}");
        }
        let mut a = acc();
        (a.srtp, a.transport) = (true, SipTransport::Tls);
        assert!(a.validate().is_ok());
        // Vor dieser Fassung gespeicherte Zugänge bleiben bei UDP.
        let old = r#"{"server":"sip.example.org","port":5060,"username":"200"}"#;
        let a: SipAccount = serde_json::from_str(old).unwrap();
        assert_eq!((a.transport, a.srtp), (SipTransport::Udp, false));
        let bad = old.replace("\"port\"", "\"transport\":\"ws\",\"port\"");
        assert!(serde_json::from_str::<SipAccount>(&bad).is_err());
        assert!(check_password("").is_err() && check_password("a\nb").is_err());
    }

    #[test]
    fn waehlbar() {
        for (i, o) in [
            ("+49 (0)30 / 123-456", "+4930123456"),
            ("(030) 123 456", "030123456"),
            ("tel:+4930123456", "+4930123456"),
            ("*62#", "*62#"),
            ("110", "110"),
        ] {
            assert_eq!(dialable(i).unwrap(), o, "{i}");
        }
        for i in [
            "",
            "+",
            " - ",
            "12+3",
            "0800-ABC",
            "1@evil.test",
            "1;x=y",
            "1\n2",
            &"1".repeat(41),
        ] {
            assert!(dialable(i).is_err(), "{i:?}");
        }
    }

    #[test]
    fn nummern_vergleichen() {
        for n in [
            "030 123456",
            "0049 30 123456",
            "+49 (0) 30 123456".replace("(0) ", "(0)").as_str(),
            "4930123456",
        ] {
            assert!(same_number(n, "+4930123456"), "{n}");
        }
        assert!(!same_number("+4130123456", "+4930123456"));
        assert!(
            !same_number("123456", "+4930123456"),
            "nur Endziffern gleich"
        );
        assert!(same_number("200", "200"));
        assert!(!same_number("", ""));
        assert!(!same_number("4912", "+4912"), "kurze interne Nummer");
    }

    #[test]
    fn anrufliste() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let e = |at: i64| HistoryEntry {
            incoming: true,
            number: "1".into(),
            remote_name: None,
            at,
            seconds: 0,
            outcome: "missed".into(),
        };
        add_history(&c, (0..150).map(e).collect()).unwrap();
        add_history(&c, (100..250).map(e).collect()).unwrap();
        let h = history(&c).unwrap();
        assert_eq!((h.len(), h[0].at), (HISTORY_MAX, 249));
        clear_history(&c).unwrap();
        assert!(history(&c).unwrap().is_empty());
        set_account(&c, Some(&acc().validate().unwrap())).unwrap();
        assert_eq!(account(&c).unwrap().unwrap().username, "+4930123");
        set_account(&c, None).unwrap();
        assert!(account(&c).unwrap().is_none());
    }

    #[test]
    fn verpasste_seit_dem_letzten_ansehen() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let e = |at: i64, incoming: bool, outcome: &str| HistoryEntry {
            incoming,
            number: "1".into(),
            remote_name: None,
            at,
            seconds: 0,
            outcome: outcome.into(),
        };
        // Bestand vor der ersten Abfrage zählt nicht.
        add_history(&c, vec![e(10, true, "missed")]).unwrap();
        assert_eq!(missed(&c).unwrap(), 0);
        add_history(
            &c,
            vec![
                e(20, true, "missed"),
                e(21, true, "missed"),
                e(22, true, "answered"),
                e(23, true, "declined"),
                e(24, false, "noAnswer"),
            ],
        )
        .unwrap();
        assert_eq!(missed(&c).unwrap(), 2);
        assert_eq!(missed(&c).unwrap(), 2, "Abfragen allein ändert nichts");
        mark_seen(&c).unwrap();
        assert_eq!(missed(&c).unwrap(), 0);
        add_history(&c, vec![e(30, true, "missed")]).unwrap();
        assert_eq!(missed(&c).unwrap(), 1);
        clear_history(&c).unwrap();
        assert_eq!(missed(&c).unwrap(), 0);
        set_setting(&c, SEEN_KEY, "kaputt").unwrap();
        assert_eq!(missed(&c).unwrap(), 0);
    }

    /// Der Schalter hängt am Kontakt, nicht an Nummer oder Zeile, und gilt
    /// für jede Schreibweise seiner Nummern.
    #[test]
    fn ende_zu_ende_je_kontakt() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE dav_accounts (id INTEGER PRIMARY KEY, active INTEGER);
             CREATE TABLE dav_collections (id INTEGER PRIMARY KEY, account_id INTEGER, kind TEXT, enabled INTEGER);
             CREATE TABLE dav_items (id INTEGER PRIMARY KEY, collection_id INTEGER, raw TEXT, title TEXT, pending TEXT);
             INSERT INTO dav_accounts VALUES (1, 1);
             INSERT INTO dav_collections VALUES (1, 1, 'addressbook', 1), (2, 1, 'calendar', 1);",
        )
        .unwrap();
        let add = |id: i64, book: i64, uid: &str, tel: &str| {
            let raw = format!(
                "BEGIN:VCARD\r\nVERSION:3.0\r\n{uid}FN:Test {id}\r\nTEL;TYPE=CELL:{tel}\r\nEND:VCARD\r\n"
            );
            c.execute(
                "INSERT INTO dav_items VALUES (?1, ?2, ?3, 'Test', NULL)",
                rusqlite::params![id, book, raw],
            )
            .unwrap();
        };
        add(1, 1, "UID:eins\r\n", "030 123456");
        add(2, 1, "UID:zwei\r\n", "030 777");
        add(3, 1, "", "030 888");
        assert!(!wants_e2e(&c, "+4930123456").unwrap());
        set_contact_e2e(&c, 1, true).unwrap();
        set_contact_e2e(&c, 1, true).unwrap();
        assert!(contact_e2e(&c, 1).unwrap() && !contact_e2e(&c, 2).unwrap());
        assert!(wants_e2e(&c, "+4930123456").unwrap());
        // Adressbuch ausgeblendet oder abgeschaltet: Der Schalter gilt weiter.
        for (off, on) in [
            (
                "UPDATE dav_collections SET enabled = 0",
                "UPDATE dav_collections SET enabled = 1",
            ),
            (
                "UPDATE dav_accounts SET active = 0",
                "UPDATE dav_accounts SET active = 1",
            ),
        ] {
            c.execute(off, []).unwrap();
            assert!(wants_e2e(&c, "+4930123456").unwrap(), "{off}");
            c.execute(on, []).unwrap();
        }
        for n in ["030777", "", "123456"] {
            assert!(!wants_e2e(&c, n).unwrap(), "{n:?}");
        }
        // Neu abgeglichen: andere Zeile und Nummer, gleiche Kennung.
        c.execute("DELETE FROM dav_items WHERE id = 1", []).unwrap();
        add(9, 1, "UID:eins\r\n", "0171 5550000");
        assert!(contact_e2e(&c, 9).unwrap());
        assert!(wants_e2e(&c, "+491715550000").unwrap());
        assert!(!wants_e2e(&c, "030123456").unwrap());
        set_contact_e2e(&c, 9, false).unwrap();
        assert!(!wants_e2e(&c, "+491715550000").unwrap());
        // Ohne Kennung und unbekannt: Fehler statt stiller Wirkungslosigkeit.
        assert!(set_contact_e2e(&c, 3, true).is_err());
        assert!(set_contact_e2e(&c, 77, true).is_err());
        assert!(!contact_e2e(&c, 3).unwrap());
        // Beschädigte Angabe: nicht als „aus“ behandeln.
        set_setting(&c, E2E_KEY, "kaputt").unwrap();
        assert!(wants_e2e(&c, "030777").is_err());
    }
}
