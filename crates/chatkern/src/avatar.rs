//! Profilbilder vom eigenen Homeserver. Das Ergebnis ist die fremde Datei; die
//! App wandelt sie vor der Anzeige in einem eigenen Prozess um (`crates/bild`).

use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::media::Method;
use matrix_sdk::ruma::{MxcUri, uint};

use crate::{Chat, Error, Result};

/// Lädt das verkleinerte Bild oder nimmt es aus dem Speicher im Tresor.
pub async fn load(chat: &Chat, uri: &str) -> Result<Vec<u8>> {
    let uri = <&MxcUri>::from(uri);
    uri.validate().map_err(|_| Error::Picture)?;
    let size = MediaThumbnailSettings::with_method(Method::Crop, uint!(96), uint!(96));
    let request = MediaRequestParameters {
        source: MediaSource::Plain(uri.to_owned()),
        format: MediaFormat::Thumbnail(size),
    };
    let media = chat.client()?.media();
    let load: crate::Boxed<'_, _> = Box::pin(media.get_media_content(&request, true).into_future());
    let file = load.await.map_err(|_| Error::Picture)?;
    chat.check()?;
    Ok(file)
}
