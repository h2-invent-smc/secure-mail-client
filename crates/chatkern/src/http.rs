//! Einzelne Anfragen ohne SDK: Homeserver finden und die Verbindung im
//! gesperrten Zustand, in dem es keinen Speicher gibt.

use std::time::Duration;

use reqwest::{Client, ClientBuilder, RequestBuilder, redirect};
use serde::de::DeserializeOwned;
use url::Url;
use zeroize::Zeroizing;

use crate::{Error, Net, Result};

const TIMEOUT: Duration = Duration::from_secs(20);
/// Höchstgröße einer Antwort.
const MAX_BODY: usize = 256 * 1024;

/// Grundlage aller Verbindungen des Chats.
pub(crate) fn builder(net: Net) -> ClientBuilder {
    let b = Client::builder()
        .tls_backend_preconfigured(net.tls)
        .https_only(true)
        .user_agent(crate::USER_AGENT);
    match net.proxy {
        Some(p) => b.no_proxy().proxy(p),
        None => b,
    }
}

/// Nur HTTPS mit der Zertifikatsprüfung der App. Weiterleitungen folgt nur
/// die Suche nach dem Homeserver (so verlangt es die Spezifikation), höchstens
/// dreimal und nur auf HTTPS.
pub(crate) fn client(net: Net, redirects: usize) -> Result<Client> {
    let policy = match redirects {
        0 => redirect::Policy::none(),
        n => redirect::Policy::limited(n),
    };
    builder(net)
        .redirect(policy)
        .referer(false)
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| Error::Tls)
}

/// Antwort mit Status; ein zu großer Inhalt ist ein Fehler.
pub(crate) async fn send(r: RequestBuilder) -> Result<(u16, Zeroizing<Vec<u8>>)> {
    let mut resp = r.send().await.map_err(|e| crate::transport(&e))?;
    let status = resp.status().as_u16();
    let mut body = Zeroizing::new(Vec::new());
    while let Some(c) = resp.chunk().await.map_err(|e| crate::transport(&e))? {
        if body.len() + c.len() > MAX_BODY {
            return Err(Error::Connect);
        }
        body.extend_from_slice(&c);
    }
    Ok((status, body))
}

/// `GET` mit JSON-Antwort. `None`: kein Status 200 oder kein passendes JSON.
pub(crate) async fn get_json<T: DeserializeOwned>(c: &Client, url: Url) -> Result<Option<T>> {
    let (status, body) = send(c.get(url)).await?;
    Ok((status == 200)
        .then(|| serde_json::from_slice(&body).ok())
        .flatten())
}

/// Adresse eines Endpunkts unter dem Homeserver, auch mit Unterpfad.
pub(crate) fn endpoint(base: &Url, path: &str) -> Result<Url> {
    let mut u = base.clone();
    u.set_path(&format!("{}{path}", base.path().trim_end_matches('/')));
    Ok(u)
}
