//! SIP-Telefon: Anmeldung beim Anbieter, ein Gespräch zur Zeit, Ton über
//! Mikrofon und Lautsprecher.
//!
//! - Signalisierung (UDP, TCP oder TLS) und Ton (UDP) laufen **direkt** zum
//!   Anbieter, nie durch den Relay (Entscheidung des Inhabers). Ohne TLS und
//!   SRTP ist beides auf dem Weg dorthin nicht verschlüsselt; das Passwort
//!   geht nur als Digest-Antwort hinaus.
//! - Eine gewählte Verschlüsselung wird nie stillschweigend weggelassen:
//!   Ohne gültiges Zertifikat keine Anmeldung, ohne SRTP kein Gespräch.
//! - Angenommen werden SIP-Nachrichten nur von den Adressen des
//!   eingestellten Servers, gesendet wird nur dorthin. Fremde können die App
//!   nicht klingeln lassen.
//! - Dieses Paket kennt weder Tresor noch Kontakte.

pub mod audio;
pub mod codec;
pub mod e2e;
pub mod identity;
pub mod media;
pub mod rtp;
pub mod sdp;
pub mod srtp;
mod ua;

pub use ua::{
    Account, CallInfo, CallRecord, Observer, Outcome, Phase, Phone, Registration, Snapshot,
    Transport,
};
