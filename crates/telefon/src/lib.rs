//! SIP-Telefon: Anmeldung beim Anbieter, ein Gespräch zur Zeit, Ton über
//! Mikrofon und Lautsprecher.
//!
//! - Signalisierung und Ton laufen über UDP **direkt** zum Anbieter, nie
//!   durch den Relay (Entscheidung des Inhabers). Beides ist damit auf dem
//!   Weg zum Anbieter nicht verschlüsselt; das Passwort geht nur als
//!   Digest-Antwort hinaus.
//! - Angenommen werden SIP-Nachrichten nur von den Adressen des
//!   eingestellten Servers, gesendet wird nur dorthin. Fremde können die App
//!   nicht klingeln lassen.
//! - Dieses Paket kennt weder Tresor noch Kontakte.

pub mod audio;
pub mod codec;
pub mod media;
pub mod rtp;
pub mod sdp;
mod ua;

pub use ua::{
    Account, CallInfo, CallRecord, Observer, Outcome, Phase, Phone, Registration, Snapshot,
};
