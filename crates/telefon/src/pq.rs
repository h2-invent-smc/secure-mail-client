//! Post-Quanten-Teil des Schlüsseltauschs: ML-KEM-768 (FIPS 203) neben dem
//! X25519 der Olm-Sitzung.
//!
//! Der Tonschlüssel entsteht aus beiden Geheimnissen. Wer ein Gespräch heute
//! aufzeichnet und später X25519 bricht (Quantencomputer), hat ihn damit noch
//! nicht. Umgekehrt schadet ein Fehler in ML-KEM nicht, solange X25519 hält.
//!
//! ML-KEM kommt aus `libcrux-ml-kem`, HKDF aus `ring`; hier steht nur, wie
//! beides zusammengeführt wird: Geheimnisse hintereinander als Eingabe von
//! HKDF (NIST SP 800-56C Rev. 2, Abschn. 2), der ganze Austausch als Kontext.

use libcrux_ml_kem::mlkem768::{self, MlKem768Ciphertext, MlKem768PrivateKey, MlKem768PublicKey};
use ring::hkdf;
use zeroize::Zeroizing;

/// Öffentlicher Schlüssel.
pub(crate) const PUBLIC: usize = 1184;
/// Verpacktes Geheimnis.
pub(crate) const SEALED: usize = 1088;

pub(crate) type Secret = Zeroizing<[u8; 32]>;

/// Privater Schlüssel für ein Gespräch; wird beim Verwerfen überschrieben.
pub(crate) struct Private(Box<MlKem768PrivateKey>);

fn random<const N: usize>() -> Option<Zeroizing<[u8; N]>> {
    let mut b = Zeroizing::new([0u8; N]);
    getrandom::fill(b.as_mut_slice()).ok()?;
    Some(b)
}

pub(crate) fn generate() -> Option<(Private, [u8; PUBLIC])> {
    let (private, public) = mlkem768::generate_key_pair(*random()?).into_parts();
    Some((Private(Box::new(private)), *public.as_slice()))
}

/// Neues Geheimnis für `public`. `None`: kein gültiger Schlüssel.
pub(crate) fn seal(public: &[u8]) -> Option<([u8; SEALED], Secret)> {
    let public = MlKem768PublicKey::from(<[u8; PUBLIC]>::try_from(public).ok()?);
    // FIPS 203, Abschn. 7.2: Prüfung vor der Benutzung.
    if !mlkem768::validate_public_key(&public) {
        return None;
    }
    let (sealed, secret) = mlkem768::encapsulate(&public, *random()?);
    Some((*sealed.as_slice(), Zeroizing::new(secret)))
}

/// Verändertes `sealed` ergibt ein anderes Geheimnis, keinen Fehler
/// (FIPS 203, Abschn. 6.3).
pub(crate) fn open(private: &Private, sealed: &[u8]) -> Option<Secret> {
    let sealed = MlKem768Ciphertext::from(<[u8; SEALED]>::try_from(sealed).ok()?);
    Some(Zeroizing::new(mlkem768::decapsulate(&private.0, &sealed)))
}

/// Tonschlüssel aus dem Teil der Olm-Sitzung und dem von ML-KEM. `context`:
/// Hash über den Austausch, `role`: wer mit dem Schlüssel sendet.
pub(crate) fn combine(olm: &[u8; 32], kem: &Secret, role: u8, context: &[u8]) -> Option<Secret> {
    let mut input = Zeroizing::new([0u8; 64]);
    input[..32].copy_from_slice(olm);
    input[32..].copy_from_slice(kem.as_slice());
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Salt::new(hkdf::HKDF_SHA256, &[])
        .extract(input.as_slice())
        .expand(&[b"SMC-E2E4 media", &[role], context], hkdf::HKDF_SHA256)
        .ok()?
        .fill(out.as_mut_slice())
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hin_und_zurueck() {
        let (private, public) = generate().unwrap();
        let (sealed, a) = seal(&public).unwrap();
        assert_eq!(open(&private, &sealed).unwrap(), a);
        let (again, b) = seal(&public).unwrap();
        assert!(again != sealed && a != b, "nicht zufällig");
    }

    #[test]
    fn veraendert_oder_fremd() {
        let (private, public) = generate().unwrap();
        let (mut sealed, secret) = seal(&public).unwrap();
        let (other, _) = generate().unwrap();
        assert_ne!(open(&other, &sealed).unwrap(), secret);
        for at in [0, 500, SEALED - 1] {
            sealed[at] ^= 1;
            assert_ne!(open(&private, &sealed).unwrap(), secret, "{at}");
            sealed[at] ^= 1;
        }
        assert!(open(&private, &sealed[1..]).is_none());
        assert!(open(&private, &[]).is_none());
    }

    /// Werte außerhalb des Körpers (≥ 3329) und falsche Längen.
    #[test]
    fn ungueltiger_schluessel() {
        let (_, public) = generate().unwrap();
        assert!(seal(&public[1..]).is_none());
        assert!(seal(&[]).is_none());
        assert!(seal(&[0xff; PUBLIC]).is_none());
        let mut one = public;
        (one[0], one[1]) = (0xff, one[1] | 0x0f);
        assert!(seal(&one).is_none());
    }

    /// Jeder Teil zählt: Ohne eines der beiden Geheimnisse, für die andere
    /// Rolle oder einen anderen Austausch ist es ein anderer Schlüssel.
    #[test]
    fn beide_geheimnisse_zaehlen() {
        let kem = |b| Zeroizing::new([b; 32]);
        let key = |o: u8, k: u8, r, c: &[u8]| combine(&[o; 32], &kem(k), r, c).unwrap();
        let k = key(1, 2, 0, b"x");
        assert_eq!(k, key(1, 2, 0, b"x"));
        for other in [
            key(0, 2, 0, b"x"),
            key(1, 0, 0, b"x"),
            key(2, 1, 0, b"x"),
            key(1, 2, 1, b"x"),
            key(1, 2, 0, b"y"),
        ] {
            assert_ne!(k, other);
        }
    }
}
