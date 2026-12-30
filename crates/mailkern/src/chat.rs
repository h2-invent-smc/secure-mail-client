//! Matrix-Konto: Angaben im Tresor, ohne Token. Verbindung und Anmeldung
//! stehen in `crates/chatkern`.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::dav::ical;
use crate::error::{Error, Result};
use crate::store::{get_setting, set_setting};

const KEY: &str = "chat.account";
/// Matrix begrenzt Kennungen auf 255 Byte.
const MAX_ID: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAccount {
    /// Homeserver: nur `https://`, ohne Zugangsdaten und Abfrage.
    pub homeserver: String,
    /// `@name:example.org`
    pub user_id: String,
    pub device_id: String,
    /// Kennung der App beim Anmeldedienst; nur mit Anmeldung im Browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Der Server hat das Gerät gelöscht: Seine Schlüssel gelten nicht mehr,
    /// die nächste Anmeldung beginnt neu.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

impl ChatAccount {
    /// Prüft alle Angaben; sie können aus einer Datei außerhalb des Tresors
    /// stammen.
    pub fn validate(self) -> Result<ChatAccount> {
        let text = |s: &str| {
            !s.is_empty() && s.len() <= MAX_ID && !s.chars().any(|c| c.is_control() || c == ' ')
        };
        let user = self
            .user_id
            .strip_prefix('@')
            .and_then(|r| r.split_once(':'));
        let ok = self.base().is_some()
            && text(&self.user_id)
            && user.is_some_and(|(n, s)| !n.is_empty() && !s.is_empty())
            && text(&self.device_id)
            && self.client_id.as_deref().is_none_or(text);
        if ok {
            Ok(self)
        } else {
            Err(Error::InvalidInput("Das Matrix-Konto ist ungültig"))
        }
    }

    /// Geprüfte Adresse des Homeservers.
    pub fn base(&self) -> Option<Url> {
        if self.homeserver.len() > 500 {
            return None;
        }
        Url::parse(&self.homeserver).ok().filter(|u| {
            u.scheme() == "https"
                && u.host_str().is_some_and(|h| !h.is_empty())
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })
    }
}

/// Person aus dem Adressbuch mit Matrix-Adresse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatContact {
    pub id: String,
    pub name: String,
}

/// Kontakte mit Matrix-Adresse aus den eingeblendeten Adressbüchern.
pub fn contacts(conn: &Connection) -> Result<Vec<ChatContact>> {
    let mut st = conn.prepare(
        "SELECT i.raw
         FROM dav_items i JOIN dav_collections c ON c.id = i.collection_id
              JOIN dav_accounts a ON a.id = c.account_id
         WHERE c.kind = 'addressbook' AND a.active = 1 AND c.enabled = 1
           AND (i.pending IS NULL OR i.pending <> 'delete')
           AND instr(lower(i.raw), 'matrix:') > 0
         ORDER BY i.title COLLATE NOCASE, i.id",
    )?;
    let rows: Vec<String> = st
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows
        .iter()
        .filter_map(|raw| ical::contact(raw).ok())
        .flat_map(|c| {
            let name = c.full_name;
            c.chats.into_iter().map(move |id| ChatContact {
                id,
                name: name.clone(),
            })
        })
        .collect())
}

pub fn account(conn: &Connection) -> Result<Option<ChatAccount>> {
    Ok(get_setting(conn, KEY)?
        .and_then(|v| serde_json::from_str::<ChatAccount>(&v).ok())
        .and_then(|a| a.validate().ok()))
}

pub fn set_account(conn: &Connection, a: Option<&ChatAccount>) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::CredentialKey;

    fn erika() -> ChatAccount {
        ChatAccount {
            homeserver: "https://matrix.example.org/".into(),
            user_id: "@erika:example.org".into(),
            device_id: "GERAET1".into(),
            client_id: None,
            gone: false,
        }
    }

    #[test]
    fn speichern_lesen_loeschen() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        assert!(account(&c).unwrap().is_none());
        let a = ChatAccount {
            gone: true,
            client_id: Some("app-1".into()),
            ..erika()
        };
        set_account(&c, Some(&a)).unwrap();
        assert_eq!(account(&c).unwrap(), Some(a));
        set_account(&c, None).unwrap();
        assert!(account(&c).unwrap().is_none());
    }

    #[test]
    fn ungueltige_angaben() {
        assert!(erika().validate().is_ok());
        let with = |f: fn(&mut ChatAccount)| {
            let mut a = erika();
            f(&mut a);
            a.validate()
        };
        assert!(with(|a| a.homeserver = "http://matrix.example.org".into()).is_err());
        assert!(with(|a| a.homeserver = "https://a:b@matrix.example.org".into()).is_err());
        assert!(with(|a| a.homeserver = "https://matrix.example.org/?x=1".into()).is_err());
        assert!(with(|a| a.user_id = "erika".into()).is_err());
        assert!(with(|a| a.user_id = "@:example.org".into()).is_err());
        assert!(with(|a| a.user_id = "@a b:example.org".into()).is_err());
        assert!(with(|a| a.device_id = String::new()).is_err());
        assert!(with(|a| a.device_id = "x".repeat(256)).is_err());
        assert!(with(|a| a.client_id = Some("a\nb".into())).is_err());
    }

    /// Ein Token geht nie an einen anderen Server oder ein anderes Konto, auch
    /// wenn jemand die Datei außerhalb des Tresors ändert.
    #[test]
    fn token_gebunden_an_server_und_konto() {
        let key = |a: &ChatAccount| CredentialKey::chat(a);
        let e = erika();
        for f in [
            (|a| a.homeserver = "https://boese.example/".into()) as fn(&mut ChatAccount),
            |a| a.user_id = "@max:example.org".into(),
            |a| a.device_id = "GERAET2".into(),
            |a| a.client_id = Some("app-1".into()),
        ] {
            let mut a = erika();
            f(&mut a);
            assert_ne!(key(&a), key(&e));
        }
        assert_eq!(
            key(&ChatAccount {
                gone: true,
                ..erika()
            }),
            key(&e)
        );
    }
}
