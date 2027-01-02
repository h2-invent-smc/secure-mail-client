//! Makros: gespeicherte Folgen von Schritten, die der Nutzer von Hand auf
//! ausgewählte Nachrichten anwendet. Anders als Regeln laufen sie nie von
//! selbst und dürfen deshalb auch Nachrichten senden.
//!
//! - Schritte: gelesen/ungelesen, markieren, Label setzen, antworten,
//!   weiterleiten, als Spam, in Ordner verschieben (auch in ein anderes
//!   Konto). Je Art höchstens ein Schritt (Labels mehrere), höchstens eine
//!   Verschiebung.
//! - Reihenfolge der Ausführung ist fest: erst Markierungen, dann Senden,
//!   zuletzt Verschieben. Scheitert eine Markierung, wird nichts gesendet;
//!   verschoben wird nur, was der SMTP-Server angenommen hat.
//! - Der Nachrichteninhalt löst nichts aus: Text und Empfänger einer
//!   Weiterleitung stehen im Makro, die Antwort geht an die Antwortadresse.
//!   Für Verschlüsselung gelten die Regeln von [`crate::send`].
//! - Makros liegen verschlüsselt im Tresor (`settings`).

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::account::Account;
use crate::drafts::ReplyMeta;
use crate::error::{Error, Result};
use crate::imap::ImapSession;
use crate::mime::{Attachment, ReplyInfo};
use crate::openpgp::{keystore, pgpmime::ForwardInfo};
use crate::send::{self, Draft, KeySet, Mark, Outgoing, Protection};
use crate::store::{self, Db};
use crate::{actions, aliases, labels, rules};

const KEY: &str = "macros";
pub const MAX_MACROS: usize = 50;
pub const MAX_STEPS: usize = 10;
pub const MAX_TEXT_CHARS: usize = 10_000;
pub const MAX_FORWARD_TO: usize = 10;
/// Höchstzahl Nachrichten je Aufruf; mit Versand deutlich weniger.
pub const MAX_BATCH: usize = 500;
pub const MAX_BATCH_SENDING: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind",
    deny_unknown_fields
)]
pub enum Step {
    MarkRead,
    MarkUnread,
    Flag,
    Label { keyword: String },
    Reply { text: String },
    Forward { to: Vec<String>, text: String },
    Spam,
    Move { folder_id: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Macro {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub steps: Vec<Step>,
}

impl Macro {
    /// Verschickt das Makro Nachrichten?
    pub fn sends(&self) -> bool {
        self.steps
            .iter()
            .any(|s| matches!(s, Step::Reply { .. } | Step::Forward { .. }))
    }
}

fn invalid(m: &'static str) -> Error {
    Error::InvalidInput(m)
}

/// Alle Makros. Ein unlesbarer Eintrag ist ein Fehler: Als leere Liste
/// gelesen, würde ihn das nächste Speichern überschreiben.
pub fn list(conn: &Connection) -> Result<Vec<Macro>> {
    match store::get_setting(conn, KEY)? {
        Some(v) => serde_json::from_str(&v).map_err(|_| Error::Protocol),
        None => Ok(Vec::new()),
    }
}

fn put(conn: &Connection, all: &[Macro]) -> Result<()> {
    let v = serde_json::to_string(all).map_err(|_| Error::Protocol)?;
    store::set_setting(conn, KEY, &v)
}

pub fn get(conn: &Connection, id: &str) -> Result<Macro> {
    list(conn)?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or(Error::NotFound)
}

/// Prüft die Eingabe der Oberfläche und vereinheitlicht sie.
fn checked(conn: &Connection, mut m: Macro) -> Result<Macro> {
    m.name = m.name.trim().to_owned();
    if m.name.is_empty() || m.name.chars().count() > 100 || m.name.chars().any(char::is_control) {
        return Err(invalid("Name des Makros fehlt oder ist zu lang"));
    }
    if m.steps.is_empty() || m.steps.len() > MAX_STEPS {
        return Err(invalid("Ein Makro braucht 1 bis 10 Schritte"));
    }
    let count = |f: fn(&Step) -> bool| m.steps.iter().filter(|s| f(s)).count();
    if count(|s| matches!(s, Step::Move { .. } | Step::Spam)) > 1 {
        return Err(invalid(
            "Höchstens eine Verschiebung (Ordner oder Spam) je Makro",
        ));
    }
    if count(|s| matches!(s, Step::MarkRead | Step::MarkUnread)) > 1 {
        return Err(invalid("Entweder gelesen oder ungelesen, nur einmal"));
    }
    if count(|s| matches!(s, Step::Reply { .. })) > 1
        || count(|s| matches!(s, Step::Forward { .. })) > 1
    {
        return Err(invalid(
            "Höchstens eine Antwort und eine Weiterleitung je Makro",
        ));
    }
    for s in &mut m.steps {
        match s {
            Step::MarkRead | Step::MarkUnread | Step::Flag | Step::Spam => {}
            Step::Label { keyword } => {
                if !labels::valid_keyword(keyword) || keyword.starts_with('$') {
                    return Err(invalid("Ungültiges Label im Makro"));
                }
            }
            Step::Reply { text } => {
                *text = checked_text(text)?;
                if text.is_empty() {
                    return Err(invalid("Der Text der Antwort fehlt"));
                }
            }
            Step::Forward { to, text } => {
                *text = checked_text(text)?;
                if to.is_empty() || to.len() > MAX_FORWARD_TO {
                    return Err(invalid("Weiterleiten an 1 bis 10 Adressen"));
                }
                for a in to {
                    *a = a.trim().to_owned();
                    if !send::valid_recipient(a) {
                        return Err(invalid("Empfängeradresse ist ungültig"));
                    }
                }
            }
            Step::Move { folder_id } => {
                folder_account(conn, *folder_id)?;
            }
        }
    }
    Ok(m)
}

fn checked_text(t: &str) -> Result<String> {
    let t = t.replace("\r\n", "\n").trim().to_owned();
    if t.chars().count() > MAX_TEXT_CHARS
        || t.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(invalid("Text ist zu lang oder enthält Steuerzeichen"));
    }
    Ok(t)
}

/// Konto eines wählbaren Ordners.
fn folder_account(conn: &Connection, id: i64) -> Result<String> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT account_id FROM folders WHERE id = ?1 AND selectable = 1",
        [id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(invalid("Den Zielordner des Makros gibt es nicht mehr"))
}

/// Speichert ein Makro (neu oder ersetzt nach `id`). Gibt es zurück.
pub fn save(conn: &Connection, m: Macro) -> Result<Macro> {
    let mut m = checked(conn, m)?;
    let mut all = list(conn)?;
    if m.id.is_empty() {
        if all.len() >= MAX_MACROS {
            return Err(invalid("Zu viele Makros (höchstens 50)"));
        }
        m.id = crate::account::new_id();
        all.push(m.clone());
    } else {
        *all.iter_mut()
            .find(|x| x.id == m.id)
            .ok_or(Error::NotFound)? = m.clone();
    }
    put(conn, &all)?;
    Ok(m)
}

/// Nimmt ein Makro aus einer Sicherung auf; Ordner müssen schon auf diesen
/// Tresor umgeschrieben sein. `false`: Das Makro gibt es schon (gleiche
/// Kennung oder gleicher Inhalt), es bleibt unverändert.
pub(crate) fn restore(conn: &Connection, m: Macro) -> Result<bool> {
    let mut all = list(conn)?;
    if all
        .iter()
        .any(|x| x.id == m.id || (x.name == m.name && x.steps == m.steps))
    {
        return Ok(false);
    }
    let mut m = checked(conn, m)?;
    if all.len() >= MAX_MACROS {
        return Err(invalid("Zu viele Makros (höchstens 50)"));
    }
    if !crate::account::valid_id(&m.id) {
        m.id = crate::account::new_id();
    }
    all.push(m);
    put(conn, &all)?;
    Ok(true)
}

pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    let mut all = list(conn)?;
    let n = all.len();
    all.retain(|m| m.id != id);
    if all.len() == n {
        return Err(Error::NotFound);
    }
    put(conn, &all)
}

/// Verschiebt ein Makro in der Liste (`up`: nach oben).
pub fn reorder(conn: &Connection, id: &str, up: bool) -> Result<()> {
    let mut all = list(conn)?;
    let i = all.iter().position(|m| m.id == id).ok_or(Error::NotFound)?;
    let j = if up {
        i.checked_sub(1)
    } else {
        (i + 1 < all.len()).then_some(i + 1)
    };
    if let Some(j) = j {
        all.swap(i, j);
        put(conn, &all)?;
    }
    Ok(())
}

/// Ziel der Verschiebung für Nachrichten eines Ordners.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub account: String,
    pub folder_id: i64,
}

/// Prüft vor der ersten Änderung, ob das Makro auf diese Nachrichten
/// anwendbar ist, und ermittelt das Ziel (`None`: nichts zu verschieben,
/// auch wenn die Nachrichten schon im Zielordner liegen).
pub fn prepare(
    conn: &Connection,
    m: &Macro,
    account: &str,
    folder_id: i64,
    message_ids: &[i64],
) -> Result<Option<Target>> {
    let max = if m.sends() {
        MAX_BATCH_SENDING
    } else {
        MAX_BATCH
    };
    if message_ids.len() > max {
        return Err(invalid("Zu viele Nachrichten auf einmal"));
    }
    // Gehören alle Nachrichten zu Konto und Ordner?
    crate::remove::plan(conn, account, folder_id, message_ids, true)?;
    let target = m.steps.iter().find_map(|s| match s {
        Step::Move { folder_id } => Some(folder_account(conn, *folder_id).map(|a| Target {
            account: a,
            folder_id: *folder_id,
        })),
        Step::Spam => Some(
            rules::junk_folder(conn, account)
                .and_then(|f| f.ok_or(invalid("Dieses Konto hat keinen Spam-Ordner")))
                .map(|folder_id| Target {
                    account: account.to_owned(),
                    folder_id,
                }),
        ),
        _ => None,
    });
    Ok(target.transpose()?.filter(|t| t.folder_id != folder_id))
}

/// Gibt es Schritte für [`mark`]?
pub fn marks(m: &Macro) -> bool {
    m.steps.iter().any(|s| {
        !matches!(
            s,
            Step::Reply { .. } | Step::Forward { .. } | Step::Move { .. }
        )
    })
}

/// Erster Abschnitt: Markierungen und Labels, erst Server, dann lokal.
pub async fn mark<D: Db>(
    db: &D,
    session: &mut ImapSession,
    account: &str,
    folder_id: i64,
    message_ids: &[i64],
    m: &Macro,
) -> Result<()> {
    use actions::Flag;
    for s in &m.steps {
        let (flag, on) = match s {
            Step::MarkRead => (Flag::Seen, true),
            Step::MarkUnread => (Flag::Seen, false),
            Step::Flag => (Flag::Flagged, true),
            Step::Label { keyword } => {
                labels::set(db, session, account, folder_id, message_ids, keyword, true).await?;
                continue;
            }
            Step::Spam => {
                // Schlüsselwort ist Zusatz; lehnt der Server es ab, wird
                // trotzdem verschoben.
                let _ = rules::set_junk(db, session, account, folder_id, message_ids).await;
                continue;
            }
            Step::Reply { .. } | Step::Forward { .. } | Step::Move { .. } => continue,
        };
        actions::set_flag(db, session, account, folder_id, message_ids, flag, on).await?;
    }
    Ok(())
}

/// Letzter Abschnitt im selben Konto. „Beantwortet“/„Weitergeleitet“ ist zu
/// diesem Zeitpunkt nur lokal vermerkt und muss vor dem Verschieben auf den
/// Server, sonst ginge es mit dem lokalen Eintrag verloren.
pub async fn move_within<D: Db>(
    db: &D,
    session: &mut ImapSession,
    account: &str,
    folder_id: i64,
    message_ids: &[i64],
    target: i64,
) -> Result<usize> {
    crate::sync::push_seen(session, account, db).await?;
    let plan = db.run(|c| actions::move_plan(c, account, folder_id, message_ids, target))?;
    actions::execute_move(db, session, account, &plan).await
}

/// Vorlage einer Nachricht für den Versand, vom Kern aus dem Original
/// ermittelt (bei verschlüsselten aus dem entschlüsselten Inhalt).
pub struct Original {
    pub reply: ReplyInfo,
    pub reply_meta: ReplyMeta,
    /// Nur nötig, wenn das Makro weiterleitet.
    pub forward: Option<(ForwardInfo, ReplyMeta, Vec<Attachment>)>,
}

/// Gebauter Versand eines Schritts.
pub struct Sending {
    pub items: Vec<Outgoing>,
    pub mark: Mark,
}

fn with_quote(text: &str, signature: &str, intro: &str, quote: &str) -> String {
    let mut b = text.to_owned();
    let sig = signature.trim();
    if !sig.is_empty() {
        b.push_str("\n\n-- \n");
        b.push_str(sig);
    }
    if !b.is_empty() {
        b.push_str("\n\n");
    }
    b.push_str(intro);
    b.push('\n');
    b.push_str(quote);
    b
}

/// Absender: die eigene Adresse (Alias oder Hauptadresse), an die das
/// Original ging, sonst die Hauptadresse. `true`: Alias.
fn sender(conn: &Connection, account: &str, received_by: &[String]) -> Result<(Account, bool)> {
    let hit = received_by
        .iter()
        .find_map(|a| aliases::resolve(conn, account, a).ok());
    match hit {
        Some(s) => Ok(s),
        None => Ok((crate::account::get(conn, account)?, false)),
    }
}

/// Baut alle Nachrichten, die das Makro für ein Original verschickt. Erst
/// wenn alle gebaut sind, darf etwas in den Postausgang: So geht nie nur
/// die Hälfte hinaus, weil etwa für die Weiterleitung ein Schlüssel fehlt.
pub fn compose(conn: &Connection, m: &Macro, account: &str, o: &Original) -> Result<Vec<Sending>> {
    let (from, is_alias) = sender(conn, account, &o.reply.others)?;
    let signature = crate::account::signature(conn, account)?;
    let auto = send::auto_encrypt(conn)?;
    let mut out = Vec::new();
    for s in &m.steps {
        let (draft, protected, mark) = match s {
            Step::Reply { text } => {
                let own = |a: &String| aliases::resolve(conn, account, a).is_ok();
                let to: Vec<String> = o
                    .reply
                    .reply_to
                    .iter()
                    .filter(|a| !own(a))
                    .cloned()
                    .collect();
                if to.is_empty() {
                    return Err(invalid(
                        "Keine Antwort möglich: Der Absender fehlt oder ist die eigene Adresse",
                    ));
                }
                let who = Some(o.reply.from.trim())
                    .filter(|f| !f.is_empty())
                    .unwrap_or("Absender");
                let d = Draft {
                    to,
                    subject: o.reply.subject.clone(),
                    body: with_quote(text, &signature, &format!("{who} schrieb:"), &o.reply.quote),
                    in_reply_to: o.reply_meta.in_reply_to.clone(),
                    references: o.reply_meta.references.clone(),
                    ..Default::default()
                };
                let protected = o.reply_meta.protected || o.reply.encrypted;
                (d, protected, Mark::Answered)
            }
            Step::Forward { to, text } => {
                let (info, meta, attachments) = o.forward.as_ref().ok_or(Error::NotFound)?;
                let d = Draft {
                    to: to.clone(),
                    subject: info.subject.clone(),
                    body: with_quote(text, &signature, "Weitergeleitete Nachricht:", &info.quote),
                    in_reply_to: meta.in_reply_to.clone(),
                    references: meta.references.clone(),
                    attachments: attachments.clone(),
                    ..Default::default()
                };
                (d, meta.protected || info.encrypted, Mark::Forwarded)
            }
            _ => continue,
        };
        let emails = send::recipient_emails(&draft.to);
        let mut keys = send::keyset(conn, account, &emails, keystore::now())?;
        if is_alias {
            // Die Kennung des eigenen Schlüssels ist die Kontoadresse.
            keys.autocrypt = false;
        }
        let protection = protection(&keys, auto || protected);
        out.push(Sending {
            items: send::compose(&from, draft, protection, protected, &keys)?,
            mark,
        });
    }
    Ok(out)
}

/// Legt alles gemeinsam im Postausgang ab (alles oder nichts) und merkt die
/// Markierung am Original für die Zeit nach der Annahme vor.
pub fn enqueue(
    conn: &Connection,
    account: &str,
    message_id: i64,
    sendings: &[Sending],
) -> Result<Vec<i64>> {
    let tx = conn.unchecked_transaction()?;
    let mut ids = Vec::new();
    for s in sendings {
        ids.extend(send::enqueue_marked(
            &tx,
            account,
            &s.items,
            Some((message_id, s.mark)),
        )?);
    }
    tx.commit()?;
    Ok(ids)
}

/// Wie die Vorgabe des Schreibfensters: verschlüsseln, wenn gewünscht und
/// alle Schlüssel da sind; signieren, wenn ein eigener Schlüssel da ist.
fn protection(keys: &KeySet, want: bool) -> Protection {
    let all = keys.own.encrypt.is_some() && keys.recipients.iter().all(|(_, c)| c.is_some());
    Protection {
        encrypt: want && all,
        sign: keys.own.signer.is_some(),
    }
}
