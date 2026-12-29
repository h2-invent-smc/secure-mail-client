//! SRTP (RFC 3711) mit Schlüsselaustausch im SDP (SDES, RFC 4568).
//!
//! Verschlüsselung, Echtheitsprüfung und Schutz vor Wiederholung kommen aus
//! `webrtc-srtp`; hier stehen nur Schlüsselübergabe und Zuordnung. Einziges
//! Verfahren ist `AES_CM_128_HMAC_SHA1_80`, das jede Gegenstelle können muss.
//!
//! Der Schlüssel steht im SDP. Er ist nur geschützt, wenn die SIP-Verbindung
//! es ist; deshalb gibt es SRTP hier nur zusammen mit TLS.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use webrtc_srtp::context::Context;
use webrtc_srtp::option::{srtcp_no_replay_protection, srtp_replay_protection};
use webrtc_srtp::protection_profile::ProtectionProfile;

pub const SUITE: &str = "AES_CM_128_HMAC_SHA1_80";
const KEY: usize = 16;
const SALT: usize = 14;
/// Fenster gegen wiederholte Pakete (RFC 3711 verlangt mindestens 64).
const REPLAY_WINDOW: usize = 128;
/// So viele Tonquellen darf das Gegenüber in einem Gespräch nutzen.
const MAX_SOURCES: usize = 8;

/// Hauptschlüssel und Salt einer Richtung.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key([u8; KEY + SALT]);

/// Nie den Schlüssel ausgeben.
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

impl Key {
    /// Neuer Schlüssel; ohne Zufall des Systems gibt es keinen.
    pub fn random() -> Option<Key> {
        let mut k = [0u8; KEY + SALT];
        getrandom::fill(&mut k).ok()?;
        Some(Key(k))
    }

    fn context(&self) -> Option<Context> {
        Context::new(
            &self.0[..KEY],
            &self.0[KEY..],
            ProtectionProfile::Aes128CmHmacSha1_80,
            Some(srtp_replay_protection(REPLAY_WINDOW)),
            Some(srtcp_no_replay_protection()),
        )
        .ok()
    }
}

/// Schlüsselangabe des Gegenübers aus `a=crypto`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crypto {
    pub tag: u32,
    pub key: Key,
}

impl Crypto {
    /// Liest den Wert von `a=crypto:`. `None`: nicht unterstützt.
    pub fn parse(value: &str) -> Option<Crypto> {
        let mut f = value.split_ascii_whitespace();
        let tag = f.next().filter(|t| t.len() <= 9)?;
        if !tag.bytes().all(|b| b.is_ascii_digit()) || !f.next()?.eq_ignore_ascii_case(SUITE) {
            return None;
        }
        let params = f.next()?;
        // `UNENCRYPTED_SRTP`, `KDR` usw. änderten den Schutz: nicht annehmen.
        // Nur die Fenstergröße ist unverbindlich.
        if f.any(|p| !p.starts_with("WSH=")) {
            return None;
        }
        let mut p = params.strip_prefix("inline:")?.split('|');
        let key = STANDARD.decode(p.next()?).ok()?;
        // Mehrere Schlüssel und MKI (`1:4`) stünden in jedem Paket.
        if p.any(|x| x.contains(':')) || params.contains(';') {
            return None;
        }
        Some(Crypto {
            tag: tag.parse().ok()?,
            key: Key(key.try_into().ok()?),
        })
    }

    /// Wert für `a=crypto:`.
    pub fn line(&self) -> String {
        format!(
            "{} {SUITE} inline:{}",
            self.tag,
            STANDARD.encode(self.key.0)
        )
    }
}

/// Verschlüsselt die eigenen Pakete.
pub struct Protect(Context);

impl Protect {
    pub fn new(key: &Key) -> Option<Protect> {
        key.context().map(Protect)
    }

    /// `None`: nicht senden, niemals unverschlüsselt ersetzen.
    pub fn packet(&mut self, rtp: &[u8]) -> Option<Vec<u8>> {
        self.0.encrypt_rtp(rtp).ok().map(|p| p.to_vec())
    }
}

/// Prüft und entschlüsselt die Pakete des Gegenübers.
pub struct Unprotect {
    key: Key,
    /// Je Tonquelle (SSRC) ein Zustand, erst nach dem ersten echten Paket:
    /// Gefälschte Pakete belegen so keinen Speicher.
    sources: Vec<(u32, Context)>,
}

impl Unprotect {
    pub fn new(key: Key) -> Unprotect {
        Unprotect {
            key,
            sources: Vec::new(),
        }
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    /// `None`: gefälscht, verändert, wiederholt oder unverschlüsselt.
    pub fn packet(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let ssrc = u32::from_be_bytes(data.get(8..12)?.try_into().ok()?);
        if let Some((_, c)) = self.sources.iter_mut().find(|(s, _)| *s == ssrc) {
            return c.decrypt_rtp(data).ok().map(|p| p.to_vec());
        }
        if self.sources.len() >= MAX_SOURCES {
            return None;
        }
        let mut c = self.key.context()?;
        let p = c.decrypt_rtp(data).ok()?.to_vec();
        self.sources.push((ssrc, c));
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Schlüssel aus RFC 3711 Anhang B.3 mit dem Paket der
    /// Referenzumsetzung libsrtp: Wir sind mit anderen Geräten verträglich.
    #[test]
    fn bekannte_testwerte() {
        let k = hex("e1f97a0d3e018be0d64fa32c06de41390ec675ad498afeebb6960b3aabe6");
        let key = Key(k.try_into().unwrap());
        let plain = hex("800f1234decafbadcafebabeabababababababababababababababab");
        let cipher =
            hex("800f1234decafbadcafebabe4e55dc4ce79978d88ca4d215949d2402b78d6acc99ea179b8dbb");
        assert_eq!(Protect::new(&key).unwrap().packet(&plain).unwrap(), cipher);
        assert_eq!(Unprotect::new(key).packet(&cipher).unwrap(), plain);
    }

    #[test]
    fn gefaelscht_wiederholt_und_ueberlauf() {
        let key = Key::random().unwrap();
        let mut tx = Protect::new(&key).unwrap();
        let mut rx = Unprotect::new(key);
        let packet = |seq: u16, ssrc: u8| {
            let mut p = vec![0x80, 8];
            p.extend(seq.to_be_bytes());
            p.extend([0, 0, 0, 1, 0, 0, 0, ssrc]);
            p.extend([0xd5; 160]);
            p
        };
        // Über den Zählerüberlauf hinweg (neuer ROC).
        let mut last = Vec::new();
        for i in 0..200u16 {
            let plain = packet(65_436u16.wrapping_add(i), 1);
            last = tx.packet(&plain).unwrap();
            assert!(!last.windows(20).any(|w| w == [0xd5; 20]), "Klartext");
            assert_eq!(rx.packet(&last).unwrap(), plain, "Paket {i}");
        }
        assert!(rx.packet(&last).is_none(), "Wiederholung");
        let good = tx.packet(&packet(100, 1)).unwrap();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 1;
            assert!(rx.packet(&bad).is_none(), "Byte {i} verändert");
        }
        assert!(rx.packet(&packet(101, 1)).is_none(), "unverschlüsselt");
        assert!(rx.packet(&good[..good.len() - 1]).is_none());
        assert!(rx.packet(&[]).is_none() && rx.packet(&[0x80; 12]).is_none());
        assert_eq!(rx.sources.len(), 1, "Fälschungen belegen Speicher");
        assert!(rx.packet(&good).is_some(), "echtes Paket danach");
        // Fremder Schlüssel.
        let mut other = Protect::new(&Key::random().unwrap()).unwrap();
        assert!(rx.packet(&other.packet(&packet(102, 1)).unwrap()).is_none());
        for s in 2..20u8 {
            let p = tx.packet(&packet(1, s)).unwrap();
            assert_eq!(rx.packet(&p).is_some(), usize::from(s) <= MAX_SOURCES);
        }
    }

    #[test]
    fn schluesselangabe() {
        let c = Crypto {
            tag: 3,
            key: Key::random().unwrap(),
        };
        assert_eq!(Crypto::parse(&c.line()), Some(c));
        assert_eq!(Crypto::parse(&format!("{}|2^20 WSH=64", c.line())), Some(c));
        assert!(!format!("{c:?}").contains(&STANDARD.encode(c.key.0)));
        for bad in [
            format!("{} UNENCRYPTED_SRTP", c.line()),
            format!("{} KDR=1", c.line()),
            format!("{}|2^20|1:4", c.line()),
            format!("{}|1:4", c.line()),
            format!("{};inline:AAAA", c.line()),
            c.line().replace(SUITE, "AES_CM_128_HMAC_SHA1_32"),
            c.line().replace(SUITE, "NULL_HMAC_SHA1_80"),
            c.line().replacen('3', "-3", 1),
            format!("1 {SUITE} inline:AAAA"),
            format!("1 {SUITE} inline:"),
            format!("1 {SUITE}"),
            String::new(),
        ] {
            assert_eq!(Crypto::parse(&bad), None, "{bad}");
        }
    }
}
