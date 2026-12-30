//! Medien vom Homeserver mit harter Grenze (#238). Das SDK lädt jede Antwort
//! vollständig in den Arbeitsspeicher und reserviert vorab so viel, wie der
//! Server ankündigt. Hier endet das Laden, sobald eine Grenze überschritten
//! ist; angekündigte Größen zählen nur, um früher abzubrechen.

use std::io::Read;
use std::time::Duration;

use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
use matrix_sdk::reqwest::StatusCode;
use matrix_sdk::ruma::MxcUri;
use matrix_sdk::ruma::api::client::authenticated_media::get_content::v1::Request as Download;
use matrix_sdk::ruma::api::{Metadata, SupportedVersions};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk_base::crypto::AttachmentDecryptor;
use matrix_sdk_base::media::store::IgnoreMediaRetentionPolicy;
use url::Url;
use zeroize::Zeroizing;

use crate::{Chat, Error, Result, http};

/// So lange darf der Server zwischen zwei Stücken schweigen.
const SILENCE: Duration = Duration::from_secs(30);

/// So viele Bytes braucht [`crate::files::detect`].
const HEAD: usize = 16;

/// Grenzen eines Ladevorgangs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    pub bytes: u64,
    pub time: Duration,
}

/// Lädt aus dem Speicher im Tresor oder vom Homeserver. Größeres ist
/// [`Error::TooLarge`] und wird nicht gespeichert.
pub(crate) async fn load(
    chat: &Chat,
    request: &MediaRequestParameters,
    max: Bounds,
) -> Result<Zeroizing<Vec<u8>>> {
    let load: crate::Boxed<'_, _> = Box::pin(async {
        tokio::time::timeout(max.time, fetch(chat, request, max.bytes))
            .await
            .map_err(|_| Error::File)?
    });
    chat.bound(load).await?
}

/// Die ersten Bytes einer Datei, höchstens [`HEAD`], um ihre Art zu erkennen.
/// Mehr lädt sie nicht; die Prüfsumme bleibt ungeprüft.
pub(crate) async fn head(chat: &Chat, source: &MediaSource) -> Result<Vec<u8>> {
    let request = MediaRequestParameters {
        source: source.clone(),
        format: MediaFormat::File,
    };
    let load: crate::Boxed<'_, _> = Box::pin(async {
        if let Ok(Some(f)) = cached(chat, &request, 1_000_000).await {
            return Ok(f[..f.len().min(HEAD)].to_vec());
        }
        let file = download(chat, &request, HEAD as u64, true).await?;
        let mut out = vec![0; file.len()];
        match source {
            MediaSource::Plain(_) => out.copy_from_slice(&file),
            MediaSource::Encrypted(info) => {
                let mut from: &[u8] = &file;
                let info = info.as_ref().clone().into();
                let mut from =
                    AttachmentDecryptor::new(&mut from, info).map_err(|_| Error::File)?;
                from.read_exact(&mut out).map_err(|_| Error::File)?;
            }
        }
        Ok(out)
    });
    let load = tokio::time::timeout(SILENCE, load);
    chat.bound(load).await?.map_err(|_| Error::File)?
}

/// Aus dem Speicher im Tresor. Größeres als `max` liest er gar nicht erst.
async fn cached(
    chat: &Chat,
    request: &MediaRequestParameters,
    max: u64,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    match chat.media.bounded(request, max).await {
        Ok(Some(Some(f))) => Ok(Some(Zeroizing::new(f))),
        Ok(Some(None)) => Err(large(max)),
        Ok(None) => Ok(None),
        Err(_) => Err(Error::File),
    }
}

async fn fetch(
    chat: &Chat,
    request: &MediaRequestParameters,
    max: u64,
) -> Result<Zeroizing<Vec<u8>>> {
    if let Some(f) = cached(chat, request, max).await? {
        return Ok(f);
    }
    let file = download(chat, request, max, false).await?;
    let file = match &request.source {
        MediaSource::Plain(_) => file,
        MediaSource::Encrypted(info) => {
            let mut from: &[u8] = &file;
            let info = info.as_ref().clone().into();
            let mut from = AttachmentDecryptor::new(&mut from, info).map_err(|_| Error::File)?;
            let mut out = Zeroizing::new(Vec::with_capacity(file.len()));
            // Prüft am Ende die Prüfsumme aus der Nachricht.
            from.read_to_end(&mut out).map_err(|_| Error::File)?;
            out
        }
    };
    chat.check()?;
    // Ohne Platz im Speicher lädt die App beim nächsten Mal neu.
    if let Ok(store) = chat.client()?.media_store().lock().await {
        let keep = IgnoreMediaRetentionPolicy::No;
        let _ = store.add_media_content(request, file.to_vec(), keep).await;
    }
    Ok(file)
}

/// Lädt vom Homeserver, noch verschlüsselt. `cut`: Nach `max` Bytes ist
/// Schluss, statt dass Größeres ein Fehler wäre.
async fn download(
    chat: &Chat,
    request: &MediaRequestParameters,
    max: u64,
    cut: bool,
) -> Result<Zeroizing<Vec<u8>>> {
    let client = chat.client()?;
    let uri = match &request.source {
        MediaSource::Plain(u) => u,
        MediaSource::Encrypted(f) => &f.url,
    };
    let versions = client.supported_versions().await;
    let versions = versions.map_err(|_| Error::File)?;
    // Der Server verkleinert nur, was er lesen kann.
    let thumbnail = match (&request.source, &request.format) {
        (MediaSource::Plain(_), MediaFormat::Thumbnail(t)) => Some(t),
        _ => None,
    };
    let (url, signed) = address(&chat.homeserver, uri, thumbnail, &versions)?;
    let file = match get(chat, &url, signed, max, cut).await {
        // Abgelaufenes Token: einmal erneuern.
        Err(Failed::Token) if signed => {
            client
                .refresh_access_token()
                .await
                .map_err(|_| Error::File)?;
            get(chat, &url, signed, max, cut).await
        }
        r => r,
    };
    file.map_err(|f| match f {
        Failed::Token => Error::File,
        Failed::Other(e) => e,
    })
}

fn large(max: u64) -> Error {
    Error::TooLarge(max / 1_000_000)
}

enum Failed {
    /// Das Token gilt nicht mehr.
    Token,
    Other(Error),
}

async fn get(
    chat: &Chat,
    url: &Url,
    signed: bool,
    max: u64,
    cut: bool,
) -> std::result::Result<Zeroizing<Vec<u8>>, Failed> {
    let other = |e| Failed::Other(e);
    // Statt der Zeitgrenze der übrigen Anfragen gelten [`Bounds`].
    let mut r = chat
        .http
        .get(url.clone())
        .timeout(Duration::from_secs(86_400));
    if signed {
        let token = chat.client.access_token().ok_or(Failed::Token)?;
        r = r.bearer_auth(token);
    }
    let quiet = || other(Error::File);
    let sent = tokio::time::timeout(SILENCE, r.send()).await;
    let mut answer = sent.map_err(|_| quiet())?.map_err(|_| quiet())?;
    match answer.status() {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED => return Err(Failed::Token),
        _ => return Err(quiet()),
    }
    if !cut && answer.content_length().is_some_and(|l| l > max) {
        return Err(other(large(max)));
    }
    let mut file = Zeroizing::new(Vec::new());
    loop {
        let next = tokio::time::timeout(SILENCE, answer.chunk()).await;
        let Some(c) = next.map_err(|_| quiet())?.map_err(|_| quiet())? else {
            return Ok(file);
        };
        if (file.len() + c.len()) as u64 > max {
            if cut {
                let left = max as usize - file.len();
                file.extend_from_slice(&c[..left]);
                return Ok(file);
            }
            return Err(other(large(max)));
        }
        file.extend_from_slice(&c);
    }
}

/// Adresse und ob sie das Token verlangt.
fn address(
    base: &Url,
    uri: &MxcUri,
    thumbnail: Option<&MediaThumbnailSettings>,
    versions: &SupportedVersions,
) -> Result<(Url, bool)> {
    let (server, id) = uri.parts().map_err(|_| Error::File)?;
    let signed = Download::PATH_BUILDER.is_supported(versions);
    let root = if signed {
        "/_matrix/client/v1/media"
    } else {
        "/_matrix/media/v3"
    };
    let mut url = http::endpoint(base, root)?;
    let kind = if thumbnail.is_some() {
        "thumbnail"
    } else {
        "download"
    };
    url.path_segments_mut()
        .map_err(|()| Error::File)?
        .extend([kind, server.as_str(), id]);
    if let Some(t) = thumbnail {
        url.query_pairs_mut()
            .append_pair("width", &t.width.to_string())
            .append_pair("height", &t.height.to_string())
            .append_pair("method", t.method.as_str())
            .append_pair("animated", "false");
    }
    Ok((url, signed))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use matrix_sdk::ruma::{mxc_uri, uint};

    use super::*;

    #[test]
    fn adressen_mit_und_ohne_token() {
        let base = Url::parse("https://example.org/matrix/").unwrap();
        let uri = mxc_uri!("mxc://example.org:8448/AbC");
        let of = |v: &str| SupportedVersions::from_parts(&[v.to_owned()], &Default::default());
        let (u, signed) = address(&base, uri, None, &of("v1.11")).unwrap();
        assert!(signed);
        assert_eq!(
            u.as_str(),
            "https://example.org/matrix/_matrix/client/v1/media/download/example.org:8448/AbC"
        );
        let t = MediaThumbnailSettings::new(uint!(800), uint!(600));
        let (u, signed) = address(&base, uri, Some(&t), &of("v1.1")).unwrap();
        assert!(!signed);
        assert_eq!(
            u.as_str(),
            "https://example.org/matrix/_matrix/media/v3/thumbnail/example.org:8448/AbC?width=800&height=600&method=scale&animated=false"
        );
        let bad = <&MxcUri>::from("mxc://example.org/../x");
        assert!(address(&base, bad, None, &of("v1.11")).is_err());
    }

    /// Antwortet auf die Frage nach den Fassungen richtig und auf alles andere
    /// mit `head` und, solange jemand liest, mit weiteren Stücken. Liefert die
    /// Adresse und wie viel hinausging.
    async fn source(
        ca: &testserver::TestCa,
        head: &'static str,
        pause: Duration,
    ) -> (Url, Arc<AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let tls = tokio_rustls::TlsAcceptor::from(ca.server_config(&["localhost"]));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let sent = Arc::new(AtomicUsize::new(0));
        let count = sent.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = l.accept().await {
                let (tls, count) = (tls.clone(), count.clone());
                tokio::spawn(async move {
                    let Ok(mut s) = tls.accept(tcp).await else {
                        return;
                    };
                    let mut buf = vec![0; 8192];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if buf[..n].starts_with(b"GET /_matrix/client/versions") {
                        let v = r#"{"versions":["v1.1"]}"#;
                        let a = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{v}",
                            v.len()
                        );
                        let _ = s.write_all(a.as_bytes()).await;
                        let _ = s.shutdown().await;
                        return;
                    }
                    let _ = s.write_all(head.as_bytes()).await;
                    let chunk = [b"4000\r\n", vec![7u8; 0x4000].as_slice(), b"\r\n"].concat();
                    while s.write_all(&chunk).await.is_ok() {
                        count.fetch_add(0x4000, SeqCst);
                        tokio::time::sleep(pause).await;
                    }
                });
            }
        });
        let url = Url::parse(&format!("https://localhost:{port}")).unwrap();
        (url, sent)
    }

    /// Große, endlose und schleichende Antworten enden an der Grenze, statt
    /// Speicher zu füllen, und landen nicht im Tresor.
    #[tokio::test(flavor = "multi_thread")]
    async fn grosse_und_endlose_antworten_brechen_ab() {
        const ENDLESS: &str = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        // Eine Zahl, für die sich nie Speicher reservieren ließe.
        const HUGE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 9000000000000000\r\n\r\n";
        let ca = testserver::TestCa::new("Test-CA");
        let dir = tempfile::tempdir().unwrap();
        let pw = testserver::random_secret();
        let v = tresor::Vault::create(&dir.path().join("t"), &pw, tresor::KdfParams::MINIMUM);
        let v = Arc::new(v.unwrap());
        let mut roots = rustls::RootCertStore::empty();
        roots.add(ca.root()).unwrap();
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(ring)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let request = MediaRequestParameters {
            source: MediaSource::Plain(mxc_uri!("mxc://example.org/a").to_owned()),
            format: MediaFormat::File,
        };
        let max = Bounds {
            bytes: 3_000_000,
            time: Duration::from_secs(20),
        };
        for (head, pause, time, most) in [
            (HUGE, Duration::ZERO, max.time, 0),
            (ENDLESS, Duration::ZERO, max.time, max.bytes),
            (
                ENDLESS,
                Duration::from_millis(200),
                Duration::from_secs(1),
                0,
            ),
        ] {
            let (url, sent) = source(&ca, head, pause).await;
            let limit = crate::search::Limit::None;
            let chat = Chat::open(v.clone(), &url, tls.clone(), limit)
                .await
                .unwrap();
            let start = std::time::Instant::now();
            let r = load(&chat, &request, Bounds { time, ..max }).await;
            assert!(start.elapsed() < Duration::from_secs(10));
            if pause.is_zero() {
                assert!(matches!(r, Err(Error::TooLarge(3))), "{r:?}");
            } else {
                assert!(matches!(r, Err(Error::File)), "{r:?}");
            }
            // Darüber hinaus liegt höchstens etwas in den Puffern des Systems.
            tokio::time::sleep(Duration::from_millis(300)).await;
            let sent = sent.load(SeqCst) as u64;
            assert!(sent < most + 12_000_000, "{sent}");
            let kept = chat.client.media().get_cached_media_content(&request).await;
            assert!(kept.unwrap().is_none());

            if !pause.is_zero() {
                continue;
            }
            // Für die Art genügt der Anfang, egal wie lang die Datei ist.
            let first = super::head(&chat, &request.source).await.unwrap();
            assert_eq!(first.len(), HEAD);
            assert!(first.ends_with(&[7; 10]), "{first:?}");
            // Nach dem Speichern liegt Größeres im Tresor; von selbst lädt der
            // Verlauf es trotzdem nicht, auch nicht noch einmal vom Server.
            let store = chat.client.media_store().lock().await.unwrap();
            let keep = IgnoreMediaRetentionPolicy::No;
            store
                .add_media_content(&request, vec![1; 3_000_001], keep)
                .await
                .unwrap();
            drop(store);
            let r = load(&chat, &request, max).await;
            assert!(matches!(r, Err(Error::TooLarge(3))), "{r:?}");
            let more = Bounds {
                bytes: 3_000_001,
                ..max
            };
            assert_eq!(load(&chat, &request, more).await.unwrap().len(), 3_000_001);
            let store = chat.client.media_store().lock().await.unwrap();
            store.remove_media_content(&request).await.unwrap();
        }
    }
}
