//! Bilder, PDF und andere Dateien im Verlauf (#215, Schritt 5): laden,
//! speichern, senden. Inhalte sind fremde Dateien; anzeigen darf sie nur der
//! eigene Prozess aus `crates/bild`.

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

use crate::timeline::Timeline;
use crate::{Chat, Error, Result, text};

/// Größte Datei, die sich senden lässt, wenn der Server nichts Kleineres
/// verlangt.
pub const MAX_SEND: u64 = 100 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Image,
    Pdf,
    Video,
    Audio,
    Other,
}

/// Angaben des Absenders; keine davon ist geprüft.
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
            found(kind, c.filename(), i.and_then(|i| i.size), &c.source)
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

/// Eine Datei, die hinausgehen soll.
pub struct Outgoing {
    pub name: String,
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

    /// Lädt die ganze Datei oder nimmt sie aus dem Speicher im Tresor.
    pub async fn file(&self, chat: &Chat, key: &str) -> Result<(File, Zeroizing<Vec<u8>>)> {
        let f = self.found(key).await?;
        let data = load(chat, f.source, MediaFormat::File).await?;
        Ok((f.file, data))
    }

    /// Kleine Fassung eines Bilds für den Verlauf; ohne sie das ganze Bild.
    pub async fn preview(&self, chat: &Chat, key: &str) -> Result<Zeroizing<Vec<u8>>> {
        let f = self.found(key).await?;
        let small = match (f.preview, &f.source) {
            (Some(p), _) => load(chat, p, MediaFormat::File).await,
            (None, MediaSource::Plain(_)) if f.file.kind == Kind::Image => {
                let size = MediaThumbnailSettings::new(uint!(800), uint!(600));
                load(chat, f.source.clone(), MediaFormat::Thumbnail(size)).await
            }
            _ => Err(Error::File),
        };
        match small {
            Err(Error::File) => load(chat, f.source, MediaFormat::File).await,
            r => r,
        }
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
            config.info = Some(match f.picture {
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
            // Ohne lesbares Bild als Datei senden: Andere zeigen es sonst als
            // kaputtes Bild an.
            let mime: Mime = match (&config.info, f.mime.parse::<Mime>()) {
                (Some(AttachmentInfo::File(_)), Ok(m)) if m.type_() == mime::IMAGE => {
                    mime::APPLICATION_OCTET_STREAM
                }
                (_, Ok(m)) => m,
                _ => mime::APPLICATION_OCTET_STREAM,
            };
            let source = AttachmentSource::Data {
                bytes: f.data.to_vec(),
                filename: text::name(&f.name),
            };
            let send = self.inner.send_attachment(source, mime, config);
            let send: crate::Boxed<'_, _> = Box::pin(send.use_send_queue().into_future());
            send.await.map_err(|_| Error::Send)?;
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

async fn load(chat: &Chat, source: MediaSource, format: MediaFormat) -> Result<Zeroizing<Vec<u8>>> {
    let request = MediaRequestParameters { source, format };
    let media = chat.client()?.media();
    let load: crate::Boxed<'_, _> = Box::pin(media.get_media_content(&request, true).into_future());
    let file = Zeroizing::new(load.await.map_err(|_| Error::File)?);
    chat.check()?;
    Ok(file)
}
