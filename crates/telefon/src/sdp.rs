//! SDP (RFC 4566) für ein Tongespräch: nur, was ein Telefon braucht.
//!
//! Der Inhalt kommt vom Gegenüber und ist fremde Eingabe: begrenzte Größe,
//! nur IP-Adressen (keine Namensauflösung), nur G.711 und Tonwahl.

use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};

use crate::codec::Codec;
use crate::srtp::{Crypto, Key};

/// Höchstgröße einer Beschreibung.
const MAX_SDP: usize = 16 * 1024;
/// Nutzlastnummer für die Tonwahl (RFC 4733) in eigenen Angeboten.
pub const DTMF_PT: u8 = 101;
/// Kennung des einzigen Schlüssels in eigenen Angeboten.
const OFFER_TAG: u32 = 1;

/// Was das Gegenüber für den Ton anbietet bzw. annimmt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remote {
    pub addr: SocketAddr,
    pub codec: Codec,
    /// Nutzlastnummer für die Tonwahl, falls angeboten.
    pub dtmf: Option<u8>,
    /// Das Gegenüber sendet Ton.
    pub sends: bool,
    /// Das Gegenüber will Ton empfangen (sonst gehalten).
    pub receives: bool,
    /// Schlüssel, mit dem das Gegenüber sendet; `None`: unverschlüsselt.
    pub crypto: Option<Crypto>,
}

/// Liest die Beschreibung des Gegenübers. `None`: kein nutzbarer Ton.
///
/// `srtp`: Nur verschlüsselter Ton mit brauchbarem Schlüssel gilt, sonst nur
/// unverschlüsselter. Es wird weder herab- noch heraufgestuft.
pub fn parse(data: &[u8], srtp: bool) -> Option<Remote> {
    let profile = if srtp { "RTP/SAVP" } else { "RTP/AVP" };
    let mut crypto: Option<Crypto> = None;
    if data.len() > MAX_SDP {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    let mut session_ip: Option<IpAddr> = None;
    let mut media_ip: Option<IpAddr> = None;
    let mut port = 0u16;
    let mut formats: Vec<u8> = Vec::new();
    // Dynamische Zuordnungen aus `a=rtpmap`.
    let mut maps: Vec<(u8, String)> = Vec::new();
    let mut direction = "sendrecv";
    // 0: Sitzungsteil, 1: erster Tonteil, 2: übrige Medien (ignoriert).
    let mut part = 0;
    for line in text.lines().take(500) {
        let line = line.trim_end_matches('\r');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "m" => {
                let mut f = value.split_ascii_whitespace();
                let audio = part == 0 && f.next() == Some("audio");
                let p = f.next().and_then(|p| p.split('/').next()?.parse().ok());
                if !audio || f.next() != Some(profile) {
                    if part == 1 {
                        part = 2;
                    }
                    continue;
                }
                part = 1;
                port = p?;
                formats = f.take(40).filter_map(|x| x.parse().ok()).collect();
            }
            "c" if part < 2 => {
                let ip = value
                    .split_ascii_whitespace()
                    .nth(2)
                    .and_then(|a| a.split('/').next()?.parse().ok());
                if part == 0 {
                    session_ip = ip;
                } else {
                    media_ip = ip;
                }
            }
            "a" if part < 2 => {
                if let Some(c) = value.strip_prefix("crypto:") {
                    // Das erste brauchbare Angebot im Tonteil.
                    if srtp && part == 1 && crypto.is_none() {
                        crypto = Crypto::parse(c);
                    }
                } else if let Some(m) = value.strip_prefix("rtpmap:") {
                    if let Some((pt, name)) = m.split_once(' ')
                        && let Ok(pt) = pt.parse()
                        && maps.len() < 40
                    {
                        maps.push((pt, name.trim().to_ascii_uppercase()));
                    }
                } else if matches!(value, "sendrecv" | "sendonly" | "recvonly" | "inactive") {
                    direction = match value {
                        "sendonly" => "sendonly",
                        "recvonly" => "recvonly",
                        "inactive" => "inactive",
                        _ => "sendrecv",
                    };
                }
            }
            _ => {}
        }
    }
    if part == 0 || port == 0 || srtp != crypto.is_some() {
        return None;
    }
    let ip = media_ip.or(session_ip)?;
    // `c=IN IP4 0.0.0.0` ist die alte Form von „gehalten“ (RFC 2543).
    let old_hold = ip.is_unspecified();
    if ip.is_multicast() || ip == IpAddr::from([255, 255, 255, 255]) {
        return None;
    }
    let codec = formats.iter().find_map(|f| match f {
        8 => Some(Codec::Pcma),
        0 => Some(Codec::Pcmu),
        _ => None,
    })?;
    let dtmf = formats.iter().copied().find(|f| {
        (96..=127).contains(f)
            && maps
                .iter()
                .any(|(p, n)| p == f && n.starts_with("TELEPHONE-EVENT/8000"))
    });
    Some(Remote {
        addr: SocketAddr::new(ip, port),
        codec,
        dtmf,
        sends: matches!(direction, "sendrecv" | "sendonly"),
        receives: !old_hold && matches!(direction, "sendrecv" | "recvonly"),
        crypto,
    })
}

/// Eigene Beschreibung. Ohne `remote` ein Angebot mit beiden Codecs, sonst
/// die Antwort mit dem gewählten Codec und passender Richtung. Mit `key`
/// verschlüsselt (SRTP), dann ist es der Schlüssel der eigenen Pakete.
pub fn build(
    local: SocketAddr,
    session: u64,
    version: u64,
    remote: Option<&Remote>,
    key: Option<&Key>,
) -> Vec<u8> {
    let profile = if key.is_some() { "RTP/SAVP" } else { "RTP/AVP" };
    let ip = local.ip();
    let v = if ip.is_ipv4() { 4 } else { 6 };
    let codecs: Vec<Codec> = match remote {
        Some(r) => vec![r.codec],
        None => vec![Codec::Pcma, Codec::Pcmu],
    };
    let dtmf = match remote {
        Some(r) => r.dtmf,
        None => Some(DTMF_PT),
    };
    let mut pts: Vec<String> = codecs
        .iter()
        .map(|c| c.payload_type().to_string())
        .collect();
    pts.extend(dtmf.map(|d| d.to_string()));
    let mut s = format!(
        "v=0\r\no=- {session} {version} IN IP{v} {ip}\r\ns=-\r\nc=IN IP{v} {ip}\r\nt=0 0\r\nm=audio {} {profile} {}\r\n",
        local.port(),
        pts.join(" ")
    );
    if let Some(key) = key {
        let own = Crypto {
            tag: remote.and_then(|r| r.crypto).map_or(OFFER_TAG, |c| c.tag),
            key: *key,
        };
        let _ = write!(s, "a=crypto:{}\r\n", own.line());
    }
    for c in &codecs {
        let _ = write!(s, "a=rtpmap:{} {}/8000\r\n", c.payload_type(), c.name());
    }
    if let Some(d) = dtmf {
        let _ = write!(
            s,
            "a=rtpmap:{d} telephone-event/8000\r\na=fmtp:{d} 0-15\r\n"
        );
    }
    let dir = match remote.map(|r| (r.sends, r.receives)) {
        None | Some((true, true)) => "sendrecv",
        Some((true, false)) => "recvonly",
        Some((false, true)) => "sendonly",
        Some((false, false)) => "inactive",
    };
    let _ = write!(s, "a=ptime:20\r\na={dir}\r\n");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANGEBOT: &str = "v=0\r\no=- 1 1 IN IP4 192.0.2.10\r\ns=-\r\nc=IN IP4 192.0.2.10\r\nt=0 0\r\nm=audio 4000 RTP/AVP 9 0 8 96\r\na=rtpmap:9 G722/8000\r\na=rtpmap:96 telephone-event/8000\r\na=sendrecv\r\n";

    #[test]
    fn angebot_lesen_und_beantworten() {
        let r = parse(ANGEBOT.as_bytes(), false).unwrap();
        assert_eq!(r.addr, "192.0.2.10:4000".parse().unwrap());
        assert_eq!((r.codec, r.dtmf), (Codec::Pcmu, Some(96)));
        assert!(r.sends && r.receives);
        let own = "198.51.100.7:5004".parse().unwrap();
        let a = String::from_utf8(build(own, 7, 1, Some(&r), None)).unwrap();
        assert!(a.contains("m=audio 5004 RTP/AVP 0 96\r\n") && a.contains("a=sendrecv"));
        // Eigenes Angebot ist selbst lesbar.
        let o = parse(&build(own, 7, 1, None, None), false).unwrap();
        assert_eq!((o.codec, o.dtmf), (Codec::Pcma, Some(DTMF_PT)));
        let v6 = parse(
            &build("[2001:db8::1]:5004".parse().unwrap(), 7, 1, None, None),
            false,
        )
        .unwrap();
        assert_eq!(v6.addr, "[2001:db8::1]:5004".parse().unwrap());
    }

    #[test]
    fn halten() {
        let own = "198.51.100.7:5004".parse().unwrap();
        for (attr, sends, receives, answer) in [
            ("sendonly", true, false, "a=recvonly"),
            ("recvonly", false, true, "a=sendonly"),
            ("inactive", false, false, "a=inactive"),
        ] {
            let r = parse(
                ANGEBOT
                    .replace("a=sendrecv", &format!("a={attr}"))
                    .as_bytes(),
                false,
            )
            .unwrap();
            assert_eq!((r.sends, r.receives), (sends, receives), "{attr}");
            let a = String::from_utf8(build(own, 1, 1, Some(&r), None)).unwrap();
            assert!(a.contains(answer), "{attr}");
        }
        let alt = ANGEBOT.replace("c=IN IP4 192.0.2.10", "c=IN IP4 0.0.0.0");
        assert!(!parse(alt.as_bytes(), false).unwrap().receives);
    }

    const ADDR: &str = "192.0.2.10:4000";

    #[test]
    fn verschluesselt_oder_gar_nicht() {
        let (a, b) = (Key::random().unwrap(), Key::random().unwrap());
        let own = ADDR.parse().unwrap();
        let text = String::from_utf8(build(own, 7, 1, None, Some(&a))).unwrap();
        let o = parse(text.as_bytes(), true).unwrap();
        assert_eq!(o.crypto, Some(Crypto { tag: 1, key: a }));
        // Die Antwort nennt die Kennung aus dem Angebot und den eigenen Schlüssel.
        let offer = text.replace("a=crypto:1 ", "a=crypto:1 F8 inline:x\r\na=crypto:7 ");
        let o = parse(offer.as_bytes(), true).unwrap();
        let r = parse(&build(own, 7, 1, Some(&o), Some(&b)), true).unwrap();
        assert_eq!(r.crypto, Some(Crypto { tag: 7, key: b }));
        // Keine Herabstufung und kein Schlüssel an falscher Stelle.
        assert_eq!(parse(text.as_bytes(), false), None);
        assert_eq!(parse(ANGEBOT.as_bytes(), true), None);
        let line = text.lines().find(|l| l.starts_with("a=crypto")).unwrap();
        let bare = text.replace(&format!("{line}\r\n"), "");
        assert_eq!(parse(bare.as_bytes(), true), None, "ohne Schlüssel");
        let session = bare.replace("t=0 0\r\n", &format!("t=0 0\r\n{line}\r\n"));
        assert_eq!(parse(session.as_bytes(), true), None, "im Sitzungsteil");
        let mixed = text.replace("RTP/SAVP", "RTP/AVP");
        assert_eq!(parse(mixed.as_bytes(), true), None);
        let video = format!("{bare}m=video 5000 RTP/SAVP 96\r\n{line}\r\n");
        assert_eq!(parse(video.as_bytes(), true), None, "Schlüssel fürs Bild");
    }

    #[test]
    fn unbrauchbar() {
        for (von, nach) in [
            ("m=audio 4000", "m=audio 0"),
            ("m=audio 4000", "m=video 4000"),
            ("m=audio 4000", "m=audio 70000"),
            ("RTP/AVP 9 0 8 96", "RTP/AVP 9 96"),
            ("RTP/AVP", "RTP/SAVP"),
            ("c=IN IP4 192.0.2.10", "c=IN IP4 boese.example.org"),
            ("c=IN IP4 192.0.2.10", "c=IN IP4 224.0.0.1"),
            ("c=IN IP4 192.0.2.10", "c=IN IP4 255.255.255.255"),
        ] {
            assert_eq!(
                parse(ANGEBOT.replace(von, nach).as_bytes(), false),
                None,
                "{nach}"
            );
        }
        assert_eq!(parse(&vec![b'a'; MAX_SDP + 1], false), None);
        assert_eq!(parse(&[0xff, 0xfe], false), None);
    }

    /// Robustheit: veränderte und zufällige Eingaben führen nie zum Absturz.
    #[test]
    fn beliebige_eingaben() {
        let mut seed = 0x1234_5678_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        let key = Key::random().unwrap();
        let srtp = String::from_utf8(build(ADDR.parse().unwrap(), 7, 1, None, Some(&key))).unwrap();
        for _ in 0..20_000 {
            let mut d = srtp.as_bytes().to_vec();
            for _ in 0..1 + next() % 8 {
                let i = next() % d.len();
                match next() % 3 {
                    0 => d[i] = next() as u8,
                    1 => d.truncate(i.max(1)),
                    _ => d.insert(i, b"=:/ \r\n09"[next() % 8]),
                }
            }
            let _ = parse(&d, false);
            let _ = parse(&d, true);
        }
    }
}
