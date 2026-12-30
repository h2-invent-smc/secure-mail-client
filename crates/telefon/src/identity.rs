//! Dauerhafter Schlüssel dieses Geräts für verschlüsselte Gespräche.
//!
//! Beide Seiten zeigen sich einmal ihren öffentlichen Schlüssel als QR-Code
//! und speichern ihn beim Kontakt. Im Gespräch unterschreibt jede Seite
//! damit den laufenden Schlüsselaustausch ([`crate::e2e`]). Passt der
//! Schlüssel, entfällt der Vergleich des Codes.
//!
//! Unterschrift: Ed25519 aus `vodozemac`. Ein geheimer Schlüssel verlässt
//! das Gerät nie; im QR-Code steht nur der öffentliche.

use vodozemac::{Ed25519PublicKey, Ed25519SecretKey, Ed25519Signature};
use zeroize::Zeroizing;

/// Öffentlicher Schlüssel eines Geräts.
pub type Key = [u8; 32];

/// Länge von Schlüssel und Unterschrift.
pub(crate) const PROOF: usize = 32 + 64;
/// Anfang des Textes im QR-Code. Die Zahl steht für die Fassung.
const PREFIX: &str = "smc-telefon:1:";

pub struct Identity(Ed25519SecretKey);

impl Identity {
    /// Neuer zufälliger Schlüssel.
    pub fn generate() -> Identity {
        Identity(Ed25519SecretKey::new())
    }

    /// Für den Tresor.
    pub fn secret(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.to_base64())
    }

    pub fn from_secret(s: &str) -> Option<Identity> {
        Ed25519SecretKey::from_base64(s).ok().map(Identity)
    }

    pub fn key(&self) -> Key {
        *self.0.public_key().as_bytes()
    }

    pub(crate) fn prove(&self, bound: &[u8]) -> [u8; PROOF] {
        let mut out = [0; PROOF];
        out[..32].copy_from_slice(&self.key());
        out[32..].copy_from_slice(&self.0.sign(bound).to_bytes());
        out
    }
}

/// Schlüssel der Gegenseite, wenn seine Unterschrift zu `bound` passt.
pub(crate) fn proven(proof: &[u8], bound: &[u8]) -> Option<Key> {
    let (key, sig) = proof.split_at_checked(32)?;
    let key: Key = key.try_into().ok()?;
    Ed25519PublicKey::from_slice(&key)
        .ok()?
        .verify(bound, &Ed25519Signature::from_slice(sig).ok()?)
        .ok()?;
    Some(key)
}

/// Inhalt des QR-Codes.
pub fn to_text(key: &Key) -> Option<String> {
    let k = Ed25519PublicKey::from_slice(key).ok()?;
    Some(format!("{PREFIX}{}", k.to_base64()))
}

/// Liest den Inhalt eines QR-Codes. Es zählt nur genau das, was
/// [`to_text`] erzeugt; Leerraum am Rand (Einfügen) stört nicht.
pub fn from_text(s: &str) -> Option<Key> {
    let s = s.trim();
    let k = Ed25519PublicKey::from_base64(s.strip_prefix(PREFIX)?).ok()?;
    let key = *k.as_bytes();
    (to_text(&key)? == s).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_hin_und_zurueck() {
        let i = Identity::generate();
        let t = to_text(&i.key()).unwrap();
        assert_eq!(from_text(&t), Some(i.key()));
        assert_eq!(from_text(&format!(" {t}\n")), Some(i.key()));
        assert!(!t.contains(i.secret().as_str()), "geheimer Teil im Code");
        let again = Identity::from_secret(&i.secret()).unwrap();
        assert_eq!(again.key(), i.key());
    }

    #[test]
    fn fremder_text_zaehlt_nicht() {
        let t = to_text(&Identity::generate().key()).unwrap();
        let bad = [
            String::new(),
            "https://example.org".into(),
            t[PREFIX.len()..].into(),
            t.replace(":1:", ":2:"),
            t[..t.len() - 1].into(),
            format!("{t}A"),
            format!("{t}="),
            t.to_uppercase(),
        ];
        for b in bad {
            assert_eq!(from_text(&b), None, "{b:?}");
        }
        assert!(Identity::from_secret("kaputt").is_none());
    }

    #[test]
    fn unterschrift_gilt_nur_fuer_ihren_inhalt() {
        let i = Identity::generate();
        let p = i.prove(b"eins");
        assert_eq!(proven(&p, b"eins"), Some(i.key()));
        assert_eq!(proven(&p, b"zwei"), None);
        assert_eq!(proven(&p[..95], b"eins"), None);
        assert_eq!(proven(&[], b"eins"), None);
        // Fremder Schlüssel vor echter Unterschrift.
        let mut q = p;
        q[..32].copy_from_slice(&Identity::generate().key());
        assert_eq!(proven(&q, b"eins"), None);
        for at in 0..PROOF {
            let mut q = p;
            q[at] ^= 1;
            assert_eq!(proven(&q, b"eins"), None, "{at}");
        }
    }
}
