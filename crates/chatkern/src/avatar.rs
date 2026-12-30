//! Profilbilder vom eigenen Homeserver. Das Ergebnis ist die fremde Datei; die
//! App wandelt sie vor der Anzeige in einem eigenen Prozess um (`crates/bild`).

use std::time::Duration;

use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::media::Method;
use matrix_sdk::ruma::{MxcUri, uint};

use crate::media::{self, Bounds};
use crate::{Chat, Error, Result};

/// Größer ist kein Profilbild; so viel nimmt auch `crates/bild` an.
const MAX: Bounds = Bounds {
    bytes: 5 * 1024 * 1024,
    time: Duration::from_secs(60),
};

/// Lädt das verkleinerte Bild oder nimmt es aus dem Speicher im Tresor.
pub async fn load(chat: &Chat, uri: &str) -> Result<Vec<u8>> {
    let uri = <&MxcUri>::from(uri);
    uri.validate().map_err(|_| Error::Picture)?;
    let size = MediaThumbnailSettings::with_method(Method::Crop, uint!(96), uint!(96));
    let request = MediaRequestParameters {
        source: MediaSource::Plain(uri.to_owned()),
        format: MediaFormat::Thumbnail(size),
    };
    let file = media::load(chat, &request, MAX).await;
    match file {
        Ok(mut f) => Ok(std::mem::take(&mut *f)),
        Err(Error::Locked) => Err(Error::Locked),
        Err(_) => Err(Error::Picture),
    }
}
