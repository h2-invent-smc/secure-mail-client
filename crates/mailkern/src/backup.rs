//! Sicherung und Wiederherstellung (Konzept Abschn. 7).
//!
//! Gesichert wird, was nach einer Neuinstallation sonst fehlt: private (und
//! öffentliche) OpenPGP-Schlüssel, lokale Entwürfe mit Anhängen, der
//! Postausgang, das Adressbuch nur auf diesem Gerät, Labels, Regeln, Makros,
//! Favoriten, Kontofarben, Ansichten ([`PLAIN`]) und die Anrufliste. Was
//! außerhalb des Tresors liegt (Erscheinungsbild, Mitteilungen), reicht die
//! App als `app` durch.
//!
//! Nicht enthalten (Entscheidung des Inhabers, 2027-01-01): Konten,
//! Kalender, Relay, Passwörter und Token aller Art sowie die Anmeldungen bei
//! Telefon, Chat und Meetling. Die Konten richtet der Nutzer oder das Relay
//! zuerst wieder ein. Zu jedem Konto steht nur die Adresse in der Sicherung,
//! um Schlüssel, Entwürfe, Regeln und Signatur wieder zuzuordnen. Fehlt es
//! noch, wird das genannt; die Wiederherstellung lässt sich wiederholen und
//! legt nichts doppelt an.
//!
//! Regeln, Makros und Favoriten nennen Ordner mit ihrer lokalen Nummer. Die
//! Sicherung enthält deshalb die Ordnerliste; beim Wiederherstellen werden
//! die Nummern über Konto und Ordnername umgeschrieben. Was danach nicht
//! gültig ist (Ordner oder Konto fehlt), wird weggelassen und genannt.
//!
//! Die Datei wird mit einem eigenen Wiederherstellungsgeheimnis verschlüsselt
//! ([`tresor::backup`]). Beim Wiederherstellen bleiben Sendeaufträge
//! angehalten (Status „unklar“): gesendet wird erst nach Prüfung und
//! ausdrücklicher Bestätigung.
//!
//! Aufbau des Klartexts: `u32` Länge des Verzeichnisses (JSON) | Verzeichnis |
//! Binärdaten, auf die das Verzeichnis mit Versatz und Länge zeigt.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::account;
use crate::dav::store as dstore;
use crate::error::{Error, Result};
use crate::favorites::{self, Favorite};
use crate::labels::{self, Label};
use crate::macros::{self, Macro, Step};
use crate::rules::{self, Action, Field, Rule};
use crate::sip::{self, HistoryEntry};
use crate::store;

/// 1: mit Konten und Kalendern (weiter lesbar), 2: ohne sie.
const FORMAT: u32 = 2;
const SECRET_KEY: &str = "backup_secret";
const LAST_KEY: &str = "backup_last";
/// Dateiendung einer Sicherung.
pub const EXTENSION: &str = "smcsicherung";
/// Hinweis an wiederhergestellten Sendeaufträgen.
pub const RESTORED_NOTE: &str = "Aus einer Sicherung wiederhergestellt. Bitte prüfen, ob die Nachricht bereits gesendet wurde, und erst dann erneut senden.";

/// Einfache Einstellungen, die unverändert übernommen werden, wenn sie im
/// Ziel noch nicht gesetzt sind. Ungültige Werte verwerfen die Stellen, die
/// sie lesen. Zugangsdaten und Geheimnisse gehören nie hierher.
const PLAIN: [&str; 10] = [
    "ui.conversation_expanded",
    "ui.conversation_view",
    "ui.html_default",
    "ui.read_after_seconds",
    "ui.flag_color",
    "calendar.default_view",
    "calendar.work_hours",
    "auto_encrypt",
    "autocrypt_send",
    // Kontakte, mit denen nur Ende-zu-Ende telefoniert wird (Schutzregel).
    "phone.e2e",
];
/// Legt Klartextkopien verschlüsselter Nachrichten an: nur übernehmen,
/// solange keine Nachrichten da sind, sonst könnte die Sicherung eine
/// bewusste Abschaltung aufheben.
const SEARCH_ENCRYPTED: &str = "search_encrypted";
const MAX_PLAIN: usize = 64 * 1024;

/// Was eine Sicherung enthält oder was wiederhergestellt wurde.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contents {
    pub accounts: usize,
    pub keys: usize,
    pub drafts: usize,
    pub attachments: usize,
    pub outbox: usize,
    pub dav_items: usize,
    pub labels: usize,
    pub rules: usize,
    pub macros: usize,
    /// Termine im Kalender auf diesem Gerät, die nicht gesichert wurden.
    pub local_events: usize,
    /// Adressen von Konten, die hier noch fehlen: Was an ihnen hängt, wurde
    /// nicht übernommen.
    pub missing_accounts: Vec<String>,
    /// Einstellungen und Ansichten sind enthalten.
    pub settings: bool,
    /// Namen von Labels, Regeln, Makros, die nicht übernommen werden konnten.
    pub not_restored: Vec<String>,
    /// Bereits vorhandene Einträge, die unverändert blieben.
    pub skipped: usize,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Blob {
    off: u64,
    len: u64,
}

#[derive(Serialize, Deserialize)]
struct AccountRec {
    id: String,
    name: String,
    email: String,
    username: String,
    imap_host: String,
    imap_port: i64,
    imap_security: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_security: String,
    signature: String,
    sync_minutes: i64,
}

/// Verweis auf ein Konto; die Zugangsdaten sind nicht enthalten.
#[derive(Serialize, Deserialize)]
struct AccountRef {
    id: String,
    email: String,
    signature: String,
}

/// Ordner, auf den Regeln, Makros und Favoriten verweisen können.
#[derive(Serialize, Deserialize)]
struct FolderRec {
    id: i64,
    account_id: String,
    name: String,
    delimiter: Option<String>,
    special_use: Option<String>,
    selectable: bool,
}

#[derive(Serialize, Deserialize)]
struct KeyRec {
    account_id: Option<String>,
    secret: bool,
    data: Blob,
}

#[derive(Serialize, Deserialize)]
struct AttachmentRec {
    name: String,
    mime: String,
    data: Blob,
}

#[derive(Serialize, Deserialize)]
struct DraftRec {
    account_id: String,
    to: String,
    cc: String,
    bcc: String,
    subject: String,
    body: String,
    html: Option<String>,
    encrypt: bool,
    sign: bool,
    protected: bool,
    in_reply_to: Option<String>,
    refs: String,
    created: i64,
    updated: i64,
    attachments: Vec<AttachmentRec>,
}

#[derive(Serialize, Deserialize)]
struct OutboxRec {
    account_id: String,
    raw: Blob,
    env_from: String,
    env_to: String,
    subject: String,
    created: i64,
}

#[derive(Serialize, Deserialize)]
struct DavAccountRec {
    id: String,
    name: String,
    url: String,
    username: String,
    local: bool,
    active: bool,
    sync_minutes: i64,
}

#[derive(Serialize, Deserialize)]
struct DavCollectionRec {
    account_id: String,
    kind: String,
    href: String,
    name: String,
    color: Option<String>,
    enabled: bool,
    items: Vec<DavItemRec>,
}

#[derive(Serialize, Deserialize)]
struct DavItemRec {
    href: String,
    etag: Option<String>,
    raw: String,
    title: String,
    subtitle: String,
    start_at: Option<i64>,
    end_at: Option<i64>,
    recurring: bool,
    conflict_raw: Option<String>,
    pending: Option<String>,
    base_raw: Option<String>,
    pending_error: Option<String>,
    server_gone: bool,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    created: i64,
    accounts: Vec<AccountRec>,
    keys: Vec<KeyRec>,
    drafts: Vec<DraftRec>,
    outbox: Vec<OutboxRec>,
    dav_accounts: Vec<DavAccountRec>,
    collections: Vec<DavCollectionRec>,
    /// Fehlt in Sicherungen vor dieser Erweiterung.
    #[serde(default)]
    settings: Option<Settings>,
}

/// Einstellungen. Ältere Programmfassungen überlesen diesen Teil.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    accounts: Vec<AccountRef>,
    folders: Vec<FolderRec>,
    labels: Vec<Label>,
    rules: Vec<Rule>,
    macros: Vec<Macro>,
    favorites: Vec<Favorite>,
    account_colors: BTreeMap<String, String>,
    account_order: Vec<String>,
    calls: Vec<HistoryEntry>,
    plain: BTreeMap<String, String>,
    /// Einstellungen außerhalb des Tresors; Inhalt kennt nur die App.
    app: Option<serde_json::Value>,
}

impl Manifest {
    fn contents(&self) -> Contents {
        Contents {
            accounts: self.accounts.len(),
            keys: self.keys.len(),
            drafts: self.drafts.len(),
            attachments: self.drafts.iter().map(|d| d.attachments.len()).sum(),
            outbox: self.outbox.len(),
            dav_items: self.collections.iter().map(|c| c.items.len()).sum(),
            labels: self.settings.as_ref().map_or(0, |s| s.labels.len()),
            rules: self.settings.as_ref().map_or(0, |s| s.rules.len()),
            macros: self.settings.as_ref().map_or(0, |s| s.macros.len()),
            settings: self.settings.is_some(),
            local_events: 0,
            missing_accounts: Vec::new(),
            not_restored: Vec::new(),
            skipped: 0,
        }
    }
}

/// Binärteil, in den Schlüssel, Anhänge und Rohnachrichten geschrieben werden.
struct Blobs(Zeroizing<Vec<u8>>);

impl Blobs {
    fn put(&mut self, b: &[u8]) -> Blob {
        let off = self.0.len() as u64;
        self.0.extend_from_slice(b);
        Blob {
            off,
            len: b.len() as u64,
        }
    }
}

fn get(blobs: &[u8], b: Blob) -> Result<&[u8]> {
    let start = usize::try_from(b.off).map_err(|_| Error::BackupFormat)?;
    let len = usize::try_from(b.len).map_err(|_| Error::BackupFormat)?;
    let end = start.checked_add(len).ok_or(Error::BackupFormat)?;
    blobs.get(start..end).ok_or(Error::BackupFormat)
}

// ---------------------------------------------------------------------------
// Wiederherstellungsgeheimnis

/// Ist ein Wiederherstellungsgeheimnis eingerichtet?
pub fn has_secret(conn: &Connection) -> Result<bool> {
    Ok(setting(conn, SECRET_KEY)?.is_some())
}

/// Erzeugt ein neues Wiederherstellungsgeheimnis und hinterlegt es im
/// Tresor, damit weitere Sicherungen ohne erneute Eingabe möglich sind.
/// Es wird nur hier einmal zurückgegeben; ältere Sicherungen bleiben mit
/// ihrem bisherigen Geheimnis lesbar.
pub fn new_secret(conn: &Connection) -> Result<Zeroizing<String>> {
    let s = tresor::backup::new_secret().map_err(|_| Error::Encryption)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![SECRET_KEY, s.as_str()],
    )?;
    Ok(s)
}

/// Vorschlag für den Dateinamen, z. B. `Sicherung-2026-12-10.smcsicherung`.
pub fn file_name(now: i64, tz: &jiff::tz::TimeZone) -> String {
    let date = jiff::Timestamp::from_second(now)
        .map(|t| tz.to_datetime(t).date().to_string())
        .unwrap_or_default();
    format!("Sicherung-{date}.{EXTENSION}")
}

/// Zeitpunkt der letzten Sicherung (Unix-Sekunden).
pub fn last_backup(conn: &Connection) -> Result<Option<i64>> {
    Ok(setting(conn, LAST_KEY)?.and_then(|v| v.parse().ok()))
}

fn setting(conn: &Connection, key: &str) -> Result<Option<Zeroizing<String>>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .map(Zeroizing::new))
}

// ---------------------------------------------------------------------------
// Sichern

/// Erstellt eine verschlüsselte Sicherung mit dem hinterlegten Geheimnis.
/// `app`: Einstellungen der App, die außerhalb des Tresors liegen.
pub fn create(
    conn: &Connection,
    now: i64,
    app: Option<serde_json::Value>,
) -> Result<(Vec<u8>, Contents)> {
    let secret = setting(conn, SECRET_KEY)?.ok_or(Error::InvalidInput(
        "Zuerst ein Wiederherstellungsgeheimnis einrichten",
    ))?;
    let (plain, contents) = export(conn, now, app)?;
    let sealed = tresor::backup::seal(&secret, &plain).map_err(|e| match e {
        tresor::Error::InvalidValue(m) => Error::InvalidInput(m),
        _ => Error::Encryption,
    })?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![LAST_KEY, now.to_string()],
    )?;
    Ok((sealed, contents))
}

fn export_settings(conn: &Connection, app: Option<serde_json::Value>) -> Result<Settings> {
    let mut plain = BTreeMap::new();
    for key in PLAIN.into_iter().chain([SEARCH_ENCRYPTED]) {
        if let Some(v) = store::get_setting(conn, key)? {
            plain.insert(key.to_owned(), v);
        }
    }
    Ok(Settings {
        accounts: collect(
            conn,
            "SELECT id, email, signature FROM accounts ORDER BY created, id",
            |r| {
                Ok(AccountRef {
                    id: r.get(0)?,
                    email: r.get(1)?,
                    signature: r.get(2)?,
                })
            },
        )?,
        folders: collect(
            conn,
            "SELECT id, account_id, name, delimiter, special_use, selectable
             FROM folders ORDER BY id",
            |r| {
                Ok(FolderRec {
                    id: r.get(0)?,
                    account_id: r.get(1)?,
                    name: r.get(2)?,
                    delimiter: r.get(3)?,
                    special_use: r.get(4)?,
                    selectable: r.get(5)?,
                })
            },
        )?,
        labels: labels::list(conn)?,
        rules: rules::list(conn)?,
        macros: macros::list(conn)?,
        favorites: favorites::list(conn)?,
        account_colors: favorites::colors(conn)?,
        account_order: account::order(conn)?,
        calls: sip::history(conn)?,
        plain,
        app,
    })
}

fn export(
    conn: &Connection,
    now: i64,
    app: Option<serde_json::Value>,
) -> Result<(Zeroizing<Vec<u8>>, Contents)> {
    let mut blobs = Blobs(Zeroizing::new(Vec::new()));

    let raw_keys = collect(
        conn,
        "SELECT account_id, secret, data FROM pgp_keys ORDER BY imported, fingerprint",
        |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, bool>(1)?,
                Zeroizing::new(r.get::<_, Vec<u8>>(2)?),
            ))
        },
    )?;
    let keys = raw_keys
        .iter()
        .map(|(a, s, d)| KeyRec {
            account_id: a.clone(),
            secret: *s,
            data: blobs.put(d),
        })
        .collect();

    let draft_rows = collect(
        conn,
        "SELECT id, account_id, to_addrs, cc_addrs, bcc_addrs, subject, body, html,
                encrypt, sign, protected, in_reply_to, refs, created, updated
         FROM drafts
         WHERE id NOT IN (SELECT draft_id FROM draft_origins WHERE changed = 0)
         ORDER BY id",
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                DraftRec {
                    account_id: r.get(1)?,
                    to: r.get(2)?,
                    cc: r.get(3)?,
                    bcc: r.get(4)?,
                    subject: r.get(5)?,
                    body: r.get(6)?,
                    html: r.get(7)?,
                    encrypt: r.get(8)?,
                    sign: r.get(9)?,
                    protected: r.get(10)?,
                    in_reply_to: r.get(11)?,
                    refs: r.get(12)?,
                    created: r.get(13)?,
                    updated: r.get(14)?,
                    attachments: Vec::new(),
                },
            ))
        },
    )?;
    let mut drafts = Vec::with_capacity(draft_rows.len());
    for (id, mut d) in draft_rows {
        let atts = collect(
            conn,
            &format!(
                "SELECT name, mime, data FROM compose_attachments WHERE draft_id = {id} ORDER BY id"
            ),
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    Zeroizing::new(r.get::<_, Vec<u8>>(2)?),
                ))
            },
        )?;
        d.attachments = atts
            .iter()
            .map(|(name, mime, data)| AttachmentRec {
                name: name.clone(),
                mime: mime.clone(),
                data: blobs.put(data),
            })
            .collect();
        drafts.push(d);
    }

    // Postausgang: alles, was noch nicht angenommen wurde.
    let out_rows = collect(
        conn,
        "SELECT account_id, raw, env_from, env_to, subject, created
         FROM outbox WHERE status <> 'accepted' ORDER BY id",
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                Zeroizing::new(r.get::<_, Vec<u8>>(1)?),
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        },
    )?;
    let outbox = out_rows
        .iter()
        .map(|(a, raw, f, t, s, c)| OutboxRec {
            account_id: a.clone(),
            raw: blobs.put(raw),
            env_from: f.clone(),
            env_to: t.clone(),
            subject: s.clone(),
            created: *c,
        })
        .collect();

    // Nur das Adressbuch auf diesem Gerät. Sein Konto umfasst auch den
    // Kalender; der kommt ohne Termine mit.
    let dav_accounts = collect(
        conn,
        "SELECT id, name, url, username, local, active, sync_minutes
         FROM dav_accounts WHERE local = 1",
        |r| {
            Ok(DavAccountRec {
                id: r.get(0)?,
                name: r.get(1)?,
                url: r.get(2)?,
                username: r.get(3)?,
                local: r.get(4)?,
                active: r.get(5)?,
                sync_minutes: r.get(6)?,
            })
        },
    )?;
    let coll_rows = collect(
        conn,
        "SELECT c.id, c.account_id, c.kind, c.href, c.name, c.color, c.enabled
         FROM dav_collections c JOIN dav_accounts a ON a.id = c.account_id
         WHERE a.local = 1 ORDER BY c.id",
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                DavCollectionRec {
                    account_id: r.get(1)?,
                    kind: r.get(2)?,
                    href: r.get(3)?,
                    name: r.get(4)?,
                    color: r.get(5)?,
                    enabled: r.get(6)?,
                    items: Vec::new(),
                },
            ))
        },
    )?;
    let mut collections = Vec::with_capacity(coll_rows.len());
    let mut local_events = 0;
    for (id, mut c) in coll_rows {
        if c.kind == "calendar" {
            let n: i64 = conn.query_row(
                "SELECT count(*) FROM dav_items WHERE collection_id = ?1",
                [id],
                |r| r.get(0),
            )?;
            local_events += n as usize;
            collections.push(c);
            continue;
        }
        c.items = collect(
            conn,
            &format!(
                "SELECT href, etag, raw, title, subtitle, start_at, end_at, recurring,
                        conflict_raw, pending, base_raw, pending_error, server_gone
                 FROM dav_items WHERE collection_id = {id} ORDER BY id"
            ),
            |r| {
                Ok(DavItemRec {
                    href: r.get(0)?,
                    etag: r.get(1)?,
                    raw: r.get(2)?,
                    title: r.get(3)?,
                    subtitle: r.get(4)?,
                    start_at: r.get(5)?,
                    end_at: r.get(6)?,
                    recurring: r.get(7)?,
                    conflict_raw: r.get(8)?,
                    pending: r.get(9)?,
                    base_raw: r.get(10)?,
                    pending_error: r.get(11)?,
                    server_gone: r.get(12)?,
                })
            },
        )?;
        collections.push(c);
    }

    let manifest = Manifest {
        format: FORMAT,
        created: now,
        accounts: Vec::new(),
        keys,
        drafts,
        outbox,
        dav_accounts,
        collections,
        settings: Some(export_settings(conn, app)?),
    };
    let contents = Contents {
        local_events,
        ..manifest.contents()
    };
    let json = Zeroizing::new(serde_json::to_vec(&manifest).map_err(|_| Error::BackupFormat)?);
    let len = u32::try_from(json.len()).map_err(|_| Error::BackupFormat)?;
    let mut out = Zeroizing::new(Vec::with_capacity(4 + json.len() + blobs.0.len()));
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&blobs.0);
    Ok((out, contents))
}

fn collect<T>(
    conn: &Connection,
    sql: &str,
    f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut st = conn.prepare(sql)?;
    let v = st.query_map([], f)?.collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

// ---------------------------------------------------------------------------
// Wiederherstellen

/// Entschlüsselte und geprüfte Sicherung, noch nicht übernommen.
pub struct Opened {
    plain: Zeroizing<Vec<u8>>,
    blobs: usize,
    manifest: Manifest,
}

/// Öffnet eine Sicherung, ohne etwas zu ändern.
pub fn open(secret: &str, data: &[u8]) -> Result<Opened> {
    let plain = tresor::backup::open(secret, data).map_err(|e| match e {
        tresor::Error::WrongPassword => Error::BackupSecret,
        tresor::Error::InvalidValue(m) => Error::InvalidInput(m),
        _ => Error::BackupFormat,
    })?;
    if plain.len() < 4 {
        return Err(Error::BackupFormat);
    }
    let len = u32::from_le_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
    let json = plain.get(4..4 + len).ok_or(Error::BackupFormat)?;
    let manifest: Manifest = serde_json::from_slice(json).map_err(|_| Error::BackupFormat)?;
    if !(1..=FORMAT).contains(&manifest.format) {
        return Err(Error::BackupFormat);
    }
    Ok(Opened {
        plain,
        blobs: 4 + len,
        manifest,
    })
}

impl Opened {
    /// Einstellungen der App, die außerhalb des Tresors liegen.
    pub fn app(&self) -> Option<&serde_json::Value> {
        self.manifest.settings.as_ref()?.app.as_ref()
    }

    /// Übernimmt den Inhalt. Vorhandene Daten werden nie überschrieben; schon
    /// vorhandene Einträge zählen als übersprungen. Alles oder nichts: bei
    /// einem Fehler bleibt der Tresor unverändert.
    pub fn restore(&self, conn: &mut Connection, now: i64) -> Result<Contents> {
        let blobs = self.plain.get(self.blobs..).ok_or(Error::BackupFormat)?;
        restore_into(conn, &self.manifest, blobs, now)
    }
}

fn restore_into(conn: &mut Connection, m: &Manifest, blobs: &[u8], now: i64) -> Result<Contents> {
    let mut done = Contents::default();
    let tx = conn.transaction()?;
    // Konten (nur Format 1): gleiche Kennung, sonst gleiche Adresse und gleicher Server.
    let mut account_map = HashMap::new();
    for a in &m.accounts {
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM accounts WHERE id = ?1
                 UNION ALL
                 SELECT id FROM accounts WHERE lower(email) = lower(?2) AND lower(username) = lower(?3) AND lower(imap_host) = lower(?4)
                 LIMIT 1",
                params![a.id, a.email, a.username, a.imap_host],
                |r| r.get(0),
            )
            .optional()?;
        let id = match existing {
            Some(id) => {
                done.skipped += 1;
                id
            }
            None => {
                let new = account::NewAccount {
                    name: a.name.clone(),
                    email: a.email.clone(),
                    username: a.username.clone(),
                    imap: account::Server {
                        host: a.imap_host.clone(),
                        port: u16::try_from(a.imap_port).map_err(|_| Error::BackupFormat)?,
                        security: account::Security::parse(&a.imap_security)?,
                    },
                    smtp: account::Server {
                        host: a.smtp_host.clone(),
                        port: u16::try_from(a.smtp_port).map_err(|_| Error::BackupFormat)?,
                        security: account::Security::parse(&a.smtp_security)?,
                    },
                }
                .validate()?;
                // Bisherige Kennung, damit gespeicherte Passwörter im
                // Schlüsselbund wieder passen; sonst eine neue.
                let acc = match account::create_with_id(&tx, &a.id, new.clone()) {
                    Ok(acc) => acc,
                    Err(Error::InvalidInput(_)) => account::create(&tx, new)?,
                    Err(e) => return Err(e),
                };
                account::set_signature(&tx, &acc.id, &a.signature)?;
                if account::set_sync_minutes(&tx, &acc.id, a.sync_minutes as u32).is_err() {
                    // Ungültiger Takt: Standard behalten.
                }
                done.accounts += 1;
                acc.id
            }
        };
        account_map.insert(a.id.clone(), id);
    }
    // Format 2: nur zuordnen, nie anlegen.
    let mut absent = HashMap::new();
    for a in m.settings.iter().flat_map(|s| &s.accounts) {
        let id: Option<String> = tx
            .query_row(
                "SELECT id FROM accounts WHERE id = ?1 OR lower(email) = lower(?2)
                 ORDER BY id = ?1 DESC, created, id LIMIT 1",
                params![a.id, a.email],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            absent.insert(a.id.as_str(), a.email.as_str());
            done.missing_accounts.push(a.email.clone());
            continue;
        };
        if account::signature(&tx, &id)?.is_empty() {
            account::set_signature(&tx, &id, &a.signature)?;
        }
        account_map.insert(a.id.clone(), id);
    }
    // `None`: Das Konto fehlt hier noch und ist oben schon genannt.
    let map_account = |id: &str| match account_map.get(id) {
        Some(a) => Ok(Some(a.clone())),
        None if absent.contains_key(id) => Ok(None),
        None => Err(Error::BackupFormat),
    };

    // Schlüssel über den normalen Import (prüft Format und Zuordnung).
    for k in &m.keys {
        let account = match (&k.account_id, k.secret) {
            (Some(a), _) => match map_account(a)? {
                Some(a) => Some(a),
                None => continue,
            },
            (None, true) => return Err(Error::BackupFormat),
            (None, false) => None,
        };
        let data = get(blobs, k.data)?;
        let res = crate::openpgp::keystore::import_tx(&tx, data, account.as_deref(), now)?;
        for r in res {
            if r.action == crate::openpgp::keystore::ImportAction::Added {
                done.keys += 1;
            } else {
                // Schon vorhanden, zusammengeführt oder einem anderen Konto
                // zugeordnet: bestehende Zuordnung bleibt.
                done.skipped += 1;
            }
        }
    }

    for d in &m.drafts {
        let Some(account) = map_account(&d.account_id)? else {
            continue;
        };
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM drafts WHERE account_id = ?1 AND created = ?2
                            AND subject = ?3 AND body = ?4)",
            params![account, d.created, d.subject, d.body],
            |r| r.get(0),
        )?;
        if exists {
            done.skipped += 1;
            continue;
        }
        if d.attachments.len() > crate::drafts::MAX_COMPOSE_ATTACHMENTS {
            return Err(Error::BackupFormat);
        }
        // Bezüge auf Nachrichten (reply_to, forward_of) gelten nur im
        // alten Tresor und entfallen; In-Reply-To/References bleiben.
        tx.execute(
            "INSERT INTO drafts (account_id, to_addrs, cc_addrs, bcc_addrs, subject, body, html,
                                 encrypt, sign, protected, in_reply_to, refs, created, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                account,
                d.to,
                d.cc,
                d.bcc,
                d.subject,
                d.body,
                d.html.as_deref().map(crate::html::sanitize).transpose()?,
                d.encrypt,
                d.sign,
                d.protected,
                d.in_reply_to,
                d.refs,
                d.created,
                d.updated
            ],
        )?;
        let draft_id = tx.last_insert_rowid();
        done.drafts += 1;
        for a in &d.attachments {
            tx.execute(
                "INSERT INTO compose_attachments (account_id, draft_id, name, mime, data)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![account, draft_id, a.name, a.mime, get(blobs, a.data)?],
            )?;
            done.attachments += 1;
        }
    }

    for o in &m.outbox {
        let Some(account) = map_account(&o.account_id)? else {
            continue;
        };
        let raw = get(blobs, o.raw)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM outbox WHERE account_id = ?1 AND raw = ?2)",
            params![account, raw],
            |r| r.get(0),
        )?;
        if exists {
            done.skipped += 1;
            continue;
        }
        tx.execute(
            "INSERT INTO outbox (account_id, raw, env_from, env_to, subject, status, error, created)
             VALUES (?1, ?2, ?3, ?4, ?5, 'unclear', ?6, ?7)",
            params![account, raw, o.env_from, o.env_to, o.subject, RESTORED_NOTE, o.created],
        )?;
        done.outbox += 1;
    }

    // DAV-Konten: gleiche Kennung, gleiche Adresse und Benutzer, oder das
    // eine Konto „Auf diesem Gerät“.
    let mut dav_map = HashMap::new();
    for a in &m.dav_accounts {
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM dav_accounts WHERE id = ?1
                 UNION ALL
                 SELECT id FROM dav_accounts WHERE (?4 AND local = 1) OR (NOT ?4 AND url = ?2 AND username = ?3)
                 LIMIT 1",
                params![a.id, a.url, a.username, a.local],
                |r| r.get(0),
            )
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                if !a.local {
                    // Nur gültige Serveradressen übernehmen (gleiche Prüfung wie beim Anlegen).
                    crate::dav::client::parse_base(&a.url)?;
                }
                let id = account::new_id();
                tx.execute(
                    "INSERT INTO dav_accounts (id, name, url, username, local, active)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, a.name, a.url, a.username, a.local, a.active],
                )?;
                let _ = tx.execute(
                    "UPDATE dav_accounts SET sync_minutes = ?2 WHERE id = ?1",
                    params![id, a.sync_minutes],
                );
                id
            }
        };
        dav_map.insert(a.id.clone(), id);
    }

    for c in &m.collections {
        let account = dav_map.get(&c.account_id).ok_or(Error::BackupFormat)?;
        if c.kind != "calendar" && c.kind != "addressbook" {
            return Err(Error::BackupFormat);
        }
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM dav_collections WHERE account_id = ?1 AND href = ?2",
                params![account, c.href],
                |r| r.get(0),
            )
            .optional()?;
        let coll = match existing {
            Some(id) => id,
            None => {
                tx.execute(
                    "INSERT INTO dav_collections (account_id, kind, href, name, color, enabled)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![account, c.kind, c.href, c.name, c.color, c.enabled],
                )?;
                tx.last_insert_rowid()
            }
        };
        for i in &c.items {
            if let Some(p) = &i.pending
                && !matches!(p.as_str(), "create" | "update" | "delete")
            {
                return Err(Error::BackupFormat);
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO dav_items (collection_id, href, etag, raw, title, subtitle,
                     start_at, end_at, recurring, conflict_raw, pending, base_raw, pending_error, server_gone)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    coll,
                    i.href,
                    i.etag,
                    i.raw,
                    i.title,
                    i.subtitle,
                    i.start_at,
                    i.end_at,
                    i.recurring,
                    i.conflict_raw,
                    i.pending,
                    i.base_raw,
                    i.pending_error,
                    i.server_gone
                ],
            )?;
            if n == 1 {
                done.dav_items += 1;
            } else {
                done.skipped += 1;
            }
        }
    }
    if let Some(s) = &m.settings {
        let maps = Maps {
            accounts: &account_map,
            folders: restore_folders(&tx, &s.folders, &account_map)?,
        };
        restore_settings(&tx, s, &maps, &mut done)?;
    }
    tx.commit()?;
    Ok(done)
}

/// Kennungen der Sicherung → Kennungen in diesem Tresor.
struct Maps<'a> {
    accounts: &'a HashMap<String, String>,
    folders: HashMap<i64, i64>,
}

/// Ordnet die Ordner über Konto und Name zu. Für Konten ohne Ordner (noch
/// nie abgeglichen) werden sie eingetragen, damit Regeln, Makros und
/// Favoriten sofort gelten; der erste Abgleich gleicht die Liste mit dem
/// Server ab. Ohne `uidvalidity`
/// gilt der Posteingang weiter als nie abgeglichen: Regeln laufen nicht über
/// den Altbestand.
fn restore_folders(
    conn: &Connection,
    folders: &[FolderRec],
    accounts: &HashMap<String, String>,
) -> Result<HashMap<i64, i64>> {
    let mut fresh = Vec::new();
    for a in accounts.values() {
        let any: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM folders WHERE account_id = ?1)",
            [a],
            |r| r.get(0),
        )?;
        if !any {
            fresh.push(a);
        }
    }
    let mut map = HashMap::new();
    for f in folders {
        let Some(account) = accounts.get(&f.account_id) else {
            continue;
        };
        if fresh.contains(&account) {
            conn.execute(
                "INSERT OR IGNORE INTO folders (account_id, name, delimiter, special_use, selectable)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![account, f.name, f.delimiter, f.special_use, f.selectable],
            )?;
        }
        let id: Option<i64> = conn
            .query_row(
                "SELECT id FROM folders WHERE account_id = ?1 AND name = ?2",
                params![account, f.name],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = id {
            map.insert(f.id, id);
        }
    }
    Ok(map)
}

/// Schreibt Konten und Ordner einer Regel um; `None`: etwas davon fehlt.
fn map_rule(r: &Rule, maps: &Maps<'_>) -> Option<Rule> {
    let mut r = r.clone();
    if !r.account_id.is_empty() {
        r.account_id = maps.accounts.get(&r.account_id)?.clone();
    }
    for c in &mut r.conditions {
        match c.field {
            Field::Account => c.value = maps.accounts.get(&c.value)?.clone(),
            Field::Folder => c.value = maps.folders.get(&c.value.parse().ok()?)?.to_string(),
            _ => {}
        }
    }
    for a in &mut r.actions {
        if let Action::Move { folder_id } = a {
            *folder_id = *maps.folders.get(folder_id)?;
        }
    }
    Some(r)
}

fn map_macro(m: &Macro, maps: &Maps<'_>) -> Option<Macro> {
    let mut m = m.clone();
    for s in &mut m.steps {
        if let Step::Move { folder_id } = s {
            *folder_id = *maps.folders.get(folder_id)?;
        }
    }
    Some(m)
}

/// Zählt das Ergebnis eines Eintrags. Ein ungültiger Eintrag hält die
/// Wiederherstellung nicht auf, wird aber genannt.
fn count(
    r: Result<bool>,
    name: String,
    n: &mut usize,
    done: &mut (usize, Vec<String>),
) -> Result<()> {
    match r {
        Ok(true) => *n += 1,
        Ok(false) => done.0 += 1,
        Err(Error::InvalidInput(_) | Error::NotFound | Error::AccountNotFound) => done.1.push(name),
        Err(e) => return Err(e),
    }
    Ok(())
}

fn restore_settings(
    conn: &Connection,
    s: &Settings,
    maps: &Maps<'_>,
    done: &mut Contents,
) -> Result<()> {
    let mut rest = (0, Vec::new());
    for l in &s.labels {
        let name = format!("Label „{}“", l.name);
        count(labels::restore(conn, l), name, &mut done.labels, &mut rest)?;
    }
    for r in &s.rules {
        let res = map_rule(r, maps)
            .ok_or(Error::NotFound)
            .and_then(|r| rules::restore(conn, r));
        let name = format!("Regel „{}“", r.name);
        count(res, name, &mut done.rules, &mut rest)?;
    }
    for m in &s.macros {
        let res = map_macro(m, maps)
            .ok_or(Error::NotFound)
            .and_then(|m| macros::restore(conn, m));
        let name = format!("Makro „{}“", m.name);
        count(res, name, &mut done.macros, &mut rest)?;
    }
    done.skipped += rest.0;
    done.not_restored = rest.1;

    let mut favs = favorites::list(conn)?;
    for f in &s.favorites {
        if let (Some(a), Some(id)) = (
            maps.accounts.get(&f.account_id),
            maps.folders.get(&f.folder_id),
        ) && favs.len() < favorites::MAX_FAVORITES
        {
            let f = Favorite {
                account_id: a.clone(),
                folder_id: *id,
            };
            if !favs.contains(&f) {
                favs.push(f);
            }
        }
    }
    favorites::set(conn, &favs)?;

    let colors = favorites::colors(conn)?;
    for (a, key) in &s.account_colors {
        if let Some(a) = maps.accounts.get(a)
            && !colors.contains_key(a)
            && dstore::COLOR_KEYS.contains(&key.as_str())
        {
            favorites::set_color(conn, a, Some(key))?;
        }
    }
    let order: Vec<String> = s
        .account_order
        .iter()
        .filter_map(|a| maps.accounts.get(a).cloned())
        .collect();
    account::restore_order(conn, &order)?;
    let have = sip::history(conn)?;
    let calls: Vec<HistoryEntry> = s
        .calls
        .iter()
        .filter(|c| !have.contains(c))
        .cloned()
        .collect();
    if !calls.is_empty() {
        sip::add_history(conn, calls)?;
    }

    let no_mail: bool = conn.query_row("SELECT NOT EXISTS (SELECT 1 FROM messages)", [], |r| {
        r.get(0)
    })?;
    for (key, v) in &s.plain {
        if store::get_setting(conn, key)?.is_some() || v.len() > MAX_PLAIN {
            continue;
        }
        if PLAIN.contains(&key.as_str()) || (key == SEARCH_ENCRYPTED && no_mail) {
            store::set_setting(conn, key, v)?;
        } else if key == SEARCH_ENCRYPTED && v == "1" {
            done.not_restored
                .push("Einstellung „Verschlüsselte Nachrichten durchsuchbar machen“".to_owned());
        }
    }
    done.settings = true;
    Ok(())
}
