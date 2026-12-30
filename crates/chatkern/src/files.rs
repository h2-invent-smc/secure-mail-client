//! Bilder, PDF und andere Dateien im Verlauf (#215, Schritt 5): laden,
//! speichern, senden. Inhalte sind fremde Dateien; anzeigen darf sie nur der
//! eigene Prozess aus `crates/bild`.

use std::time::Duration;

use matrix_sdk::attachment::{AttachmentInfo, BaseFileInfo, BaseImageInfo, Thumbnail};
use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk::ruma::{EventId, UInt, uint};
use matrix_sdk_ui::timeline::{
    AttachmentConfig, AttachmentSource, MsgLikeKind, TimelineItemContent,
};
use mime::Mime;
use serde::Serialize;
use zeroize::Zeroizing;

use crate::media::{self, Bounds};
use crate::timeline::Timeline;
use crate::{Chat, Error, Result, text};

/// Größte Datei, die sich senden lässt, wenn der Server nichts Kleineres
/// verlangt.
pub const MAX_SEND: u64 = 100 * 1024 * 1024;

/// Bis hierhin lädt der Verlauf Dateien von selbst.
pub const MAX_AUTO: u64 = 20_000_000;
/// Größte Datei, die sich speichern lässt. Sie liegt dabei im Arbeitsspeicher.
pub const MAX_SAVE: u64 = 200_000_000;

const fn bounds(bytes: u64, seconds: u64) -> Bounds {
    Bounds {
        bytes,
        time: Duration::from_secs(seconds),
    }
}

/// Verkleinertes Bild.
const SMALL: Bounds = bounds(5_000_000, 60);
const AUTO: Bounds = bounds(MAX_AUTO, 60);
/// Große Ansicht auf Klick; mehr nimmt auch `crates/bild` nicht an.
const VIEW: Bounds = bounds(50 * 1024 * 1024, 5 * 60);
const SAVE: Bounds = bounds(MAX_SAVE, 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Image,
    Pdf,
    Video,
    Audio,
    Other,
}

/// Angaben des Absenders; keine davon ist geprüft. Die Art nach dem Inhalt
/// nennt [`Timeline::kind`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub kind: Kind,
    pub name: String,
    pub size: Option<u64>,
    /// Bildpunkte, damit die Anzeige beim Laden nicht springt.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub(crate) struct Found {
    pub file: File,
    source: MediaSource,
    /// Verkleinertes Bild des Absenders.
    preview: Option<MediaSource>,
    /// Als allgemeine Datei geschickt: Die Art steht nur im Inhalt.
    open: bool,
}

impl Found {
    async fn whole(&self, chat: &Chat, max: Bounds) -> Result<Zeroizing<Vec<u8>>> {
        load(chat, self.source.clone(), MediaFormat::File, max).await
    }

    async fn auto(&self, chat: &Chat) -> Result<Zeroizing<Vec<u8>>> {
        let size = self.file.size.ok_or(Error::NoSize)?;
        if size > MAX_AUTO {
            return Err(Error::TooLarge(MAX_AUTO / 1_000_000));
        }
        let small = match (&self.preview, &self.source) {
            _ if self.file.kind != Kind::Image => Err(Error::File),
            (Some(p), _) => load(chat, p.clone(), MediaFormat::File, SMALL).await,
            (None, MediaSource::Plain(_)) => {
                let size = MediaThumbnailSettings::new(uint!(800), uint!(600));
                let format = MediaFormat::Thumbnail(size);
                load(chat, self.source.clone(), format, SMALL).await
            }
            _ => Err(Error::File),
        };
        match small {
            Err(Error::File | Error::TooLarge(_)) => self.whole(chat, AUTO).await,
            r => r,
        }
    }
}

/// Datei einer Nachricht.
pub(crate) fn of(k: &MsgLikeKind) -> Option<Found> {
    let px = |v: Option<UInt>| v.and_then(|v| u32::try_from(v).ok()).filter(|v| *v > 0);
    let found = |kind, name: &str, size: Option<UInt>, source: &MediaSource| Found {
        file: File {
            kind,
            name: text::name(name),
            size: size.map(Into::into),
            width: None,
            height: None,
        },
        source: source.clone(),
        preview: None,
        open: false,
    };
    let message = match k {
        MsgLikeKind::Message(m) => m.msgtype(),
        MsgLikeKind::Sticker(s) => {
            let s = s.content();
            let source: MediaSource = s.source.clone().into();
            let mut f = found(Kind::Image, &s.body, s.info.size, &source);
            (f.file.width, f.file.height) = (px(s.info.width), px(s.info.height));
            f.preview = s.info.thumbnail_source.clone();
            return Some(f);
        }
        _ => return None,
    };
    Some(match message {
        MessageType::Image(c) => {
            let i = c.info.as_deref();
            let size = i.and_then(|i| i.size);
            let mut f = found(Kind::Image, c.filename(), size, &c.source);
            f.file.width = i.and_then(|i| px(i.width));
            f.file.height = i.and_then(|i| px(i.height));
            f.preview = i.and_then(|i| i.thumbnail_source.clone());
            f
        }
        MessageType::File(c) => {
            let i = c.info.as_deref();
            let pdf = i.and_then(|i| i.mimetype.as_deref()) == Some("application/pdf")
                || c.filename().to_ascii_lowercase().ends_with(".pdf");
            let kind = if pdf { Kind::Pdf } else { Kind::Other };
            let mut f = found(kind, c.filename(), i.and_then(|i| i.size), &c.source);
            f.open = true;
            f
        }
        MessageType::Video(c) => {
            let i = c.info.as_deref();
            found(Kind::Video, c.filename(), i.and_then(|i| i.size), &c.source)
        }
        MessageType::Audio(c) => {
            let i = c.info.as_deref();
            found(Kind::Audio, c.filename(), i.and_then(|i| i.size), &c.source)
        }
        _ => return None,
    })
}

/// Bild oder PDF nach dem Inhalt, nie nach Namen oder Angaben des Absenders:
/// Art und Dateityp.
pub fn detect(data: &[u8]) -> Option<(Kind, &'static str)> {
    let image = |t| Some((Kind::Image, t));
    match data {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => image("image/png"),
        [0xff, 0xd8, 0xff, ..] => image("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => image("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => image("image/webp"),
        [b'%', b'P', b'D', b'F', b'-', ..] => Some((Kind::Pdf, "application/pdf")),
        _ => None,
    }
}

/// Dateityp beim Senden. `claimed` folgt dem Namen und gilt nur, solange er
/// nichts verspricht, das Empfänger von selbst anzeigen oder abspielen.
fn sent_as(claimed: &str, data: &[u8]) -> Mime {
    if let Some((_, t)) = detect(data) {
        return t.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM);
    }
    let shown = |m: &Mime| {
        [mime::IMAGE, mime::AUDIO, mime::VIDEO].contains(&m.type_()) || *m == mime::APPLICATION_PDF
    };
    let m = claimed.parse::<Mime>().ok().filter(|m| !shown(m));
    m.unwrap_or(mime::APPLICATION_OCTET_STREAM)
}

/// Eine Datei, die hinausgehen soll.
pub struct Outgoing {
    pub name: String,
    /// Dateityp nach dem Namen; [`detect`] geht vor.
    pub mime: String,
    pub data: Zeroizing<Vec<u8>>,
    /// Nur bei Bildern, die sich lesen ließen.
    pub picture: Option<Picture>,
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Verkleinertes Bild als JPEG mit seinen Maßen.
    pub preview: Option<(Vec<u8>, u32, u32)>,
}

impl Timeline {
    async fn found(&self, key: &str) -> Result<Found> {
        match self.event(key).await?.content() {
            TimelineItemContent::MsgLike(m) => of(&m.kind).ok_or(Error::NoMessage),
            _ => Err(Error::NoMessage),
        }
    }

    /// Art der Datei. Was als allgemeine Datei kam, entscheidet sich an den
    /// ersten Bytes, nicht an Name oder Angaben des Absenders.
    pub async fn kind(&self, chat: &Chat, key: &str) -> Result<Kind> {
        let f = self.found(key).await?;
        if !f.open {
            return Ok(f.file.kind);
        }
        let uri = match &f.source {
            MediaSource::Plain(u) => u.to_string(),
            MediaSource::Encrypted(e) => e.url.to_string(),
        };
        let known = || chat.kinds.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = known().get(&uri) {
            return Ok(*k);
        }
        let head = media::head(chat, &f.source).await?;
        let kind = detect(&head).map_or(Kind::Other, |(k, _)| k);
        known().insert(uri, kind);
        Ok(kind)
    }

    /// Lädt die ganze Datei zum Speichern.
    pub async fn file(&self, chat: &Chat, key: &str) -> Result<(File, Zeroizing<Vec<u8>>)> {
        let f = self.found(key).await?;
        let data = f.whole(chat, SAVE).await?;
        Ok((f.file, data))
    }

    /// Lädt die Datei für die große Ansicht, auf Wunsch des Nutzers.
    pub async fn view(&self, chat: &Chat, key: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.found(key).await?.whole(chat, VIEW).await
    }

    /// Lädt für den Verlauf, ohne dass jemand klickt: bei Bildern möglichst
    /// die kleine Fassung, sonst die Datei. Ohne Angabe der Größe lädt nichts.
    pub async fn preview(&self, chat: &Chat, key: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.found(key).await?.auto(chat).await
    }

    /// Stellt Dateien in die Warteschlange. Die Bildunterschrift gehört zur
    /// ersten, ebenso `reply`, die beantwortete Nachricht.
    pub async fn send_files(
        &self,
        chat: &Chat,
        files: Vec<Outgoing>,
        caption: &str,
        reply: Option<&str>,
    ) -> Result<()> {
        chat.check()?;
        let max = max_send(chat).await;
        if files.iter().any(|f| f.data.len() as u64 > max) {
            return Err(Error::TooBig(max / 1_000_000));
        }
        let mut caption = self.compose(caption).await?;
        let reply = reply.map(EventId::parse).transpose();
        let mut reply = reply.map_err(|_| Error::NoMessage)?;
        for f in files {
            let mut config = AttachmentConfig {
                in_reply_to: reply.take(),
                ..Default::default()
            };
            if let Some((text, mentions)) = caption.take() {
                config.caption = Some(text);
                config.mentions = Some(mentions);
            }
            let size = UInt::try_from(f.data.len() as u64).ok();
            // Nur was sich als Bild lesen ließ, geht als Bild hinaus: Andere
            // zeigen es sonst als kaputtes Bild an.
            let mut mime = sent_as(&f.mime, &f.data);
            let image = mime.type_() == mime::IMAGE;
            config.info = Some(match f.picture.filter(|_| image) {
                Some(p) => {
                    let i = BaseImageInfo {
                        width: Some(p.width.into()),
                        height: Some(p.height.into()),
                        size,
                        ..Default::default()
                    };
                    config.thumbnail = p.preview.map(|(data, width, height)| Thumbnail {
                        size: UInt::try_from(data.len() as u64).unwrap_or_default(),
                        data,
                        content_type: mime::IMAGE_JPEG,
                        width: width.into(),
                        height: height.into(),
                    });
                    AttachmentInfo::Image(i)
                }
                None => AttachmentInfo::File(BaseFileInfo { size }),
            });
            if image && matches!(config.info, Some(AttachmentInfo::File(_))) {
                mime = mime::APPLICATION_OCTET_STREAM;
            }
            let source = AttachmentSource::Data {
                bytes: f.data.to_vec(),
                filename: text::name(&f.name),
            };
            let send = self.inner.send_attachment(source, mime, config);
            let send: crate::Boxed<'_, _> = Box::pin(send.use_send_queue().into_future());
            chat.bound(send).await?.map_err(|_| Error::Send)?;
            chat.check()?;
        }
        Ok(())
    }
}

/// Größte Datei, die der Server annimmt.
async fn max_send(chat: &Chat) -> u64 {
    let ask: crate::Boxed<'_, _> = Box::pin(chat.client.load_or_fetch_max_upload_size());
    ask.await
        .map_or(MAX_SEND, |m| u64::from(m).clamp(1, MAX_SEND))
}

async fn load(
    chat: &Chat,
    source: MediaSource,
    format: MediaFormat,
    max: Bounds,
) -> Result<Zeroizing<Vec<u8>>> {
    media::load(chat, &MediaRequestParameters { source, format }, max).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n....";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0....";

    #[test]
    fn inhalt_schlaegt_namen_und_angaben() {
        let sent = |claimed, data| sent_as(claimed, data).to_string();
        // PDF als `.png`, JPEG als `.pdf`.
        assert_eq!(sent("image/png", b"%PDF-1.7"), "application/pdf");
        assert_eq!(sent("application/pdf", JPEG), "image/jpeg");
        assert_eq!(detect(b"%PDF-1.7").unwrap().0, Kind::Pdf);
        assert_eq!(detect(JPEG).unwrap().0, Kind::Image);
        assert_eq!(sent("unsinn", PNG), "image/png");
        assert_eq!(detect(b"GIF89a").unwrap().1, "image/gif");
        assert_eq!(detect(b"RIFF\x10\0\0\0WEBPVP8 ").unwrap().1, "image/webp");
        assert_eq!(detect(b"RIFF\x10\0\0\0WAVEfmt "), None);
        // Behauptetes, das der Inhalt nicht hergibt.
        let none = "application/octet-stream";
        for c in [
            "image/svg+xml",
            "image/png",
            "application/pdf",
            "video/mp4",
            "audio/ogg",
            "",
        ] {
            assert_eq!(sent(c, b"<html>"), none, "{c}");
        }
        assert_eq!(sent("text/plain", b"Hallo"), "text/plain");
        assert_eq!(detect(b""), None);
    }
}
