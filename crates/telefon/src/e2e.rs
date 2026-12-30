//! Ende-zu-Ende-Verschlüsselung des Gesprächs zwischen zwei Secure
//! Mailclients, unabhängig von Server und Anbieter.
//!
//! Alles läuft in gewöhnlichen Tonpaketen; der Server muss nichts davon
//! kennen, darf ihren Inhalt aber nicht umwandeln.
//!
//! - **Erkennen:** Wer verschlüsseln will, sendet eine Kennung aus digitaler
//!   Stille (das Vorzeichen der Null trägt je ein Bit). Ein gewöhnliches
//!   Telefon hört nichts. Wandelt der Server den Ton um, geht sie verloren,
//!   und es bleibt beim unverschlüsselten Gespräch.
//! - **Schlüsselaustausch:** Beide Seiten würfeln je Gespräch einen Schlüssel
//!   für ihren Ton und schicken ihn über eine Olm-Sitzung (RFC 9605
//!   Abschn. 5.1: Schlüssel je Sender über einen sicheren Kanal). Alle
//!   Schlüssel gelten nur für dieses Gespräch und werden nie gespeichert.
//! - **Vergleichscode:** nach dem SAS-Verfahren von Matrix mit vorheriger
//!   Festlegung (Commitment). Ein Server, der sich dazwischenschaltet, hat
//!   einen Rateversuch bei 2^39 Möglichkeiten; der Code geht über den ganzen
//!   Austausch.
//! - **Ton:** SFrame (RFC 9605) mit AES-128-GCM.
//!
//! Alle Verfahren kommen aus `vodozemac`, `sframe` und `ring`; hier steht nur
//! der Ablauf. Einmal verschlüsselt, geht in diesem Gespräch nie wieder
//! lesbarer Ton hinaus.
//!
//! - **Zustimmung:** Eine Anfrage der Gegenseite ändert nichts am Gespräch,
//!   bis der Nutzer zustimmt.
//! - **Kein Ausweichen:** Hat der Nutzer Verschlüsselung verlangt und kommt
//!   sie nicht zustande, bleibt das Mikrofon aus, bis er ausdrücklich ohne
//!   weiterspricht ([`Secure::release`]).
//! - **Code:** Erst mit der Bestätigung gilt die Gegenseite als geprüft. Bis
//!   dahin läuft der verschlüsselte Ton, denn der Code wird vorgelesen; das
//!   gilt auch bei Kontakten mit Pflicht. Weicht er ab, ist für dieses
//!   Gespräch Schluss: kein Ton hinaus, keiner herein.
//!
//! - **Gespeicherter Schlüssel:** Beide Seiten weisen sich mit dem Schlüssel
//!   ihres Geräts aus ([`crate::identity`]). Er geht nur verschlüsselt
//!   hinaus; die Unterschrift gilt für genau diesen Austausch. Ist er beim
//!   Kontakt gespeichert, gilt die Gegenseite ohne Codevergleich als geprüft.
//!   Fehlt er oder ist es ein anderer, bleibt das Mikrofon aus, bis der
//!   Nutzer entscheidet ([`Secure::proceed`]).
//!
//! Ablauf (I: kleinere Kennung, R: größere):
//! 1. beide: Kennung
//! 2. R → I: Olm-Schlüssel, Festlegung auf den SAS-Schlüssel
//! 3. I → R: SAS-Schlüssel, Olm-Nachricht mit Tonschlüssel und Ausweis von I
//! 4. R → I: SAS-Schlüssel, Olm-Nachricht mit Tonschlüssel und Ausweis von R

use std::sync::Arc;

use ring::digest;
use serde::Serialize;
use sframe::CipherSuite;
use sframe::frame::validation::{ReplayAttackProtection, Tolerance};
use sframe::frame::{EncryptedFrameView, MediaFrameView, MonotonicCounter};
use sframe::key::{DecryptionKey, EncryptionKey};
use vodozemac::Curve25519PublicKey;
use vodozemac::olm::{Account, OlmMessage, Session, SessionConfig};
use vodozemac::sas::Sas;
use zeroize::Zeroizing;

use crate::codec::{Codec, FRAME};
use crate::identity::{self, Identity, Key, PROOF};

/// Stand der Ende-zu-Ende-Verschlüsselung.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum E2e {
    #[default]
    Off,
    /// Die Gegenseite möchte verschlüsseln; der Nutzer entscheidet.
    Asked,
    /// Gegenseite wird gefragt oder Schlüssel werden getauscht. `held`: Das
    /// Mikrofon ist solange aus.
    Pending { held: bool },
    /// Verschlüsselt. `verified`: Die Gegenseite ist geprüft, durch den
    /// gespeicherten Schlüssel oder den Codevergleich. `held`: Das Mikrofon
    /// ist aus, bis der Nutzer entscheidet.
    Active {
        code: String,
        verified: bool,
        peer: Peer,
        held: bool,
    },
    /// Kam nicht zustande. Das Mikrofon bleibt aus, bis der Nutzer
    /// entscheidet.
    Failed,
    /// War verschlüsselt, jetzt kommt kein gültiger Ton mehr an.
    Broken { code: String },
    /// Der Nutzer hat einen abweichenden Code gemeldet: Jemand hat sich
    /// dazwischengeschaltet. Endgültig für dieses Gespräch.
    Mismatch,
}

/// Wie sich die Gegenseite ausgewiesen hat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Peer {
    /// Gespeicherte Schlüssel sind gerade nicht lesbar (gesperrt, Fehler).
    Unchecked,
    /// Zum Kontakt ist kein Schlüssel gespeichert.
    New,
    /// Mit einem gespeicherten Schlüssel.
    Known,
    /// Gar nicht, obwohl einer gespeichert ist.
    Missing,
    /// Mit einem anderen als den gespeicherten.
    Other,
}

impl E2e {
    /// Geht gerade kein unverschlüsselter Ton hinaus?
    pub fn held(&self) -> bool {
        !matches!(self, E2e::Off | E2e::Asked | E2e::Pending { held: false })
    }
}

/// Verlangt die Gegenseite (Schalter am Kontakt) Verschlüsselung?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Open,
    /// Noch nicht oder nicht feststellbar: gilt wie `Required`, bis die
    /// Antwort da ist oder der Nutzer entscheidet.
    Unknown,
    Required,
}

const MAGIC: [u8; 8] = *b"SMC-E2E3";
const SUITE: CipherSuite = CipherSuite::AesGcm128Sha256;
/// Rolle als SFrame-Schlüsselnummer.
const KID: [u64; 2] = [0, 1];
/// Kopf eines Austauschpakets: Kennwort, Art, Absender, Teil, Anzahl, Länge.
const HEAD: usize = MAGIC.len() + 1 + 8 + 3;
const PART: usize = FRAME - HEAD;
/// Größte Nachricht des Austauschs: 8 Teile.
const PARTS_MAX: usize = 8;
/// Takte (20 ms) zwischen zwei Kennungen bzw. Wiederholungen.
const HELLO_EVERY: u32 = 5;
/// Solange das Mikrofon noch zu hören ist, seltener: Jede Kennung ersetzt
/// 20 ms Ton.
const HELLO_CLEAR: u32 = 25;
const REPEAT_EVERY: u32 = 10;
/// So lange hat die Gegenseite Zeit zuzustimmen: 30 s.
const ASK_LIMIT: u32 = 1500;
/// Schlüsseltausch ohne Ergebnis nach 8 s: aufgeben.
const GIVE_UP: u32 = 400;
/// Anfrage der Gegenseite erlischt 3 s nach der letzten Kennung.
const ASKED_LIMIT: u32 = 150;
/// Ohne gültigen Ton nach 5 s: gestört.
const BROKEN_AFTER: u32 = 250;
/// Wie weit ein Paket zu spät kommen darf.
const LATE: usize = 128;

type Id = [u8; 8];

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).ok()?;
    Some(b)
}

fn sha256(parts: &[&[u8]]) -> digest::Digest {
    let mut c = digest::Context::new(&digest::SHA256);
    for p in parts {
        // Länge davor: Teile sind nicht verschiebbar.
        c.update(&(p.len() as u64).to_be_bytes());
        c.update(p);
    }
    c.finish()
}

fn key_at(data: &[u8], at: usize) -> Option<Curve25519PublicKey> {
    Curve25519PublicKey::from_slice(data.get(at..at + 32)?).ok()
}

/// Die beiden Bytes für Stille: (Bit 0, Bit 1).
fn zeros(codec: Codec) -> (u8, u8) {
    match codec {
        Codec::Pcmu => (0xff, 0x7f),
        Codec::Pcma => (0xd5, 0x55),
    }
}

/// Kennung als ein Takt Stille: Kennwort, Absender, Rest null.
fn hello(codec: Codec, id: &Id) -> Vec<u8> {
    let (zero, one) = zeros(codec);
    let mut bytes = [0u8; FRAME / 8];
    bytes[..8].copy_from_slice(&MAGIC);
    bytes[8..16].copy_from_slice(id);
    (0..FRAME)
        .map(|i| match bytes[i / 8] >> (7 - i % 8) & 1 {
            0 => zero,
            _ => one,
        })
        .collect()
}

fn read_hello(codec: Codec, load: &[u8]) -> Option<Id> {
    if load.len() != FRAME {
        return None;
    }
    let (zero, one) = zeros(codec);
    let mut bytes = [0u8; FRAME / 8];
    for (i, b) in load.iter().enumerate() {
        let bit = match *b {
            b if b == zero => 0,
            b if b == one => 1,
            _ => return None,
        };
        bytes[i / 8] |= bit << (7 - i % 8);
    }
    if bytes[..8] != MAGIC || bytes[16..] != [0; 4] {
        return None;
    }
    bytes[8..16].try_into().ok()
}

/// Teilt eine Nachricht in Pakete von der Länge gewöhnlicher Tonpakete.
fn split(kind: u8, id: &Id, body: &[u8]) -> Vec<Vec<u8>> {
    let n = body.len().div_ceil(PART);
    body.chunks(PART)
        .enumerate()
        .map(|(i, c)| {
            let mut p = Vec::with_capacity(FRAME);
            p.extend_from_slice(&MAGIC);
            p.push(kind);
            p.extend_from_slice(id);
            p.extend_from_slice(&[i as u8, n as u8, c.len() as u8]);
            p.extend_from_slice(c);
            p.resize(FRAME, 0);
            p
        })
        .collect()
}

/// Sammelt die Teile der einen Nachricht, die als Nächstes erwartet wird.
struct Collect {
    kind: u8,
    from: Id,
    parts: Vec<Option<Vec<u8>>>,
}

impl Collect {
    fn new(kind: u8, from: Id) -> Collect {
        Collect {
            kind,
            from,
            parts: Vec::new(),
        }
    }

    /// Vollständige Nachricht, sobald alle Teile da sind. Es zählt nur, was
    /// [`split`] genau so erzeugt; alles andere wird verworfen.
    fn add(&mut self, load: &[u8]) -> Option<Vec<u8>> {
        if load.len() != FRAME || load[..8] != MAGIC {
            return None;
        }
        let (head, data) = load.split_at(HEAD);
        if head[8] != self.kind || head[9..17] != self.from {
            return None;
        }
        let (i, n, len) = (
            usize::from(head[17]),
            usize::from(head[18]),
            usize::from(head[19]),
        );
        if n == 0 || n > PARTS_MAX || i >= n || len == 0 || len > PART {
            return None;
        }
        // Nur das letzte Teil darf kürzer sein, dahinter stehen Nullen.
        if (i + 1 < n && len != PART) || data[len..].iter().any(|b| *b != 0) {
            return None;
        }
        // Das erste Teil legt die Anzahl fest.
        if self.parts.is_empty() {
            self.parts = vec![None; n];
        } else if self.parts.len() != n {
            return None;
        }
        // Ein abweichendes Duplikat ersetzt nichts.
        self.parts[i].get_or_insert_with(|| data[..len].to_vec());
        self.parts
            .iter()
            .cloned()
            .collect::<Option<Vec<_>>>()
            .map(|v| v.concat())
    }
}

/// Eine Seite der Tonverschlüsselung.
struct Sealer {
    key: EncryptionKey,
    counter: MonotonicCounter,
}

impl Sealer {
    fn new(kid: u64, base: &[u8]) -> Option<Sealer> {
        Some(Sealer {
            key: EncryptionKey::derive_from(SUITE, kid, base).ok()?,
            counter: MonotonicCounter::default(),
        })
    }

    fn seal(&mut self, load: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        MediaFrameView::try_new(&mut self.counter, load)
            .ok()?
            .encrypt_into(&self.key, &mut out)
            .ok()?;
        Some(out)
    }
}

struct Opener {
    key: DecryptionKey,
    replay: ReplayAttackProtection,
}

impl Opener {
    fn new(kid: u64, base: &[u8]) -> Option<Opener> {
        Some(Opener {
            key: DecryptionKey::derive_from(SUITE, kid, base).ok()?,
            replay: ReplayAttackProtection::new(kid, Tolerance::try_new(LATE).ok()?),
        })
    }

    /// Fortlaufende Nummer und Ton; `None`: unecht oder wiederholt.
    fn open(&mut self, load: &[u8]) -> Option<(u64, Vec<u8>)> {
        let mut out = Vec::new();
        let f = EncryptedFrameView::try_new(load).ok()?;
        let n = f.header().counter();
        let m = f
            .validated_decrypt_into(&self.key, &mut out, &mut self.replay)
            .ok()?;
        Some((n, m.payload().to_vec()))
    }
}

/// Offene Schritte des Austauschs.
enum Step {
    /// Kennung gesendet, noch keine Antwort.
    Hello,
    /// I: wartet auf 2.
    Offer(Collect),
    /// R: hat 2 gesendet, wartet auf 3.
    Accept {
        collect: Collect,
        account: Box<Account>,
        sas: Sas,
    },
    /// I: hat 3 gesendet, wartet auf 4.
    Reveal {
        collect: Collect,
        session: Box<Session>,
        sas: Sas,
        /// Erhaltene Nachricht 2 und eigene Nachricht 3.
        offer: Vec<u8>,
        answer: Vec<u8>,
        sealer: Sealer,
    },
}

struct Attempt {
    id: Id,
    step: Step,
    /// Pakete, die bis zur Antwort wiederholt werden.
    repeat: Vec<Vec<u8>>,
    /// Vergangene Takte.
    age: u32,
}

struct Secured {
    code: String,
    /// Code vom Nutzer bestätigt.
    verified: bool,
    /// Schlüssel, mit dem sich die Gegenseite ausgewiesen hat.
    key: Option<Key>,
    /// Der Nutzer spricht trotz fehlendem oder anderem Schlüssel.
    accepted: bool,
    sealer: Sealer,
    opener: Opener,
    /// Letzte Nachricht von R; wiederholt, bis I verschlüsselt antwortet.
    repeat: Vec<Vec<u8>>,
    heard: bool,
    age: u32,
    /// Takte seit dem letzten gültigen Ton.
    quiet: u32,
}

enum State {
    Off,
    Attempt(Box<Attempt>),
    Secured(Box<Secured>),
    Failed,
    Mismatch,
}

/// Inhalt eines empfangenen Tonpakets.
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    /// Unverschlüsselter Ton.
    Clear,
    /// Entschlüsselter Ton mit fortlaufender Nummer.
    Sealed(u64, Vec<u8>),
    /// Gehört zum Austausch; kein Ton.
    Control,
    /// Nicht wiedergeben.
    Drop,
}

/// Was in diesem Takt hinausgeht.
#[derive(Debug, PartialEq, Eq)]
pub enum Outgoing {
    /// Ton des Mikrofons, unverschlüsselt.
    Clear,
    /// Stille statt Mikrofon.
    Silence,
    /// Fertiger Inhalt eines Pakets.
    Packet(Vec<u8>),
}

/// Verschlüsselung eines Gesprächs.
pub struct Secure {
    state: State,
    /// Schon während der Anfrage kein Ton vom Mikrofon.
    required: bool,
    /// Nur wegen [`Rule::Unknown`] begonnen.
    unsure: bool,
    /// Es gab in diesem Gespräch einen eigenen Versuch.
    tried: bool,
    /// Offene Anfrage der Gegenseite: Takte seit der letzten Kennung.
    asked: Option<u32>,
    /// Der Nutzer hat abgelehnt: in diesem Gespräch nicht mehr fragen.
    declined: bool,
    /// Eigener Ausweis; gesperrt keiner.
    identity: Option<Arc<Identity>>,
    /// Gespeicherte Schlüssel des Kontakts; `None`: nicht lesbar.
    known: Option<Vec<Key>>,
}

impl Default for Secure {
    fn default() -> Self {
        Self::new()
    }
}

impl Secure {
    pub fn new() -> Secure {
        Secure {
            state: State::Off,
            required: false,
            unsure: false,
            tried: false,
            asked: None,
            declined: false,
            identity: None,
            known: None,
        }
    }

    pub fn state(&self) -> E2e {
        match &self.state {
            State::Off if self.asked.is_some() => E2e::Asked,
            State::Off => E2e::Off,
            State::Attempt(_) => E2e::Pending { held: self.held() },
            State::Secured(s) if s.quiet >= BROKEN_AFTER => E2e::Broken {
                code: s.code.clone(),
            },
            // R weiß erst mit dem ersten Paket, dass I so weit ist.
            State::Secured(s) if !s.heard => E2e::Pending { held: true },
            State::Secured(s) => {
                let peer = self.peer(s);
                E2e::Active {
                    code: s.code.clone(),
                    verified: s.verified || peer == Peer::Known,
                    peer,
                    held: self.waits(s),
                }
            }
            State::Failed => E2e::Failed,
            State::Mismatch => E2e::Mismatch,
        }
    }

    fn peer(&self, s: &Secured) -> Peer {
        match (&self.known, s.key) {
            (None, _) => Peer::Unchecked,
            (Some(k), _) if k.is_empty() => Peer::New,
            (Some(_), None) => Peer::Missing,
            (Some(k), Some(key)) if k.contains(&key) => Peer::Known,
            _ => Peer::Other,
        }
    }

    /// Wartet auf die Entscheidung des Nutzers: Die Gegenseite hat sich
    /// nicht mit dem gespeicherten Schlüssel ausgewiesen.
    fn waits(&self, s: &Secured) -> bool {
        !s.verified && !s.accepted && matches!(self.peer(s), Peer::Missing | Peer::Other)
    }

    /// Eigener Ausweis und gespeicherte Schlüssel des Kontakts. Gilt auch im
    /// laufenden Gespräch; der Ausweis zählt nur vor dem Austausch.
    pub fn identify(&mut self, own: Option<Arc<Identity>>, known: Option<Vec<Key>>) {
        self.identity = own;
        // Einmal gelesen, gilt es für das Gespräch auch nach dem Sperren.
        if known.is_some() {
            self.known = known;
        }
    }

    #[cfg(test)]
    fn peer_key(&self) -> Option<Key> {
        match &self.state {
            State::Secured(s) => s.key,
            _ => None,
        }
    }

    /// Trotz fehlendem oder anderem Schlüssel verschlüsselt sprechen, um den
    /// Code zu vergleichen. `code` ist der angezeigte.
    pub fn proceed(&mut self, code: &str) {
        if let State::Secured(s) = &mut self.state
            && s.code == code
        {
            s.accepted = true;
        }
    }

    /// Geht gerade kein unverschlüsselter Ton hinaus? Gilt auch für
    /// Tastentöne, die sich nicht verschlüsseln lassen.
    pub fn held(&self) -> bool {
        match &self.state {
            State::Off => false,
            State::Attempt(a) => self.required || !matches!(a.step, Step::Hello),
            State::Secured(_) | State::Failed | State::Mismatch => true,
        }
    }

    /// Verschlüsselung verlangen oder einer Anfrage zustimmen. `required`:
    /// Schon bis zur Antwort der Gegenseite bleibt das Mikrofon aus.
    pub fn request(&mut self, required: bool) {
        self.unsure = false;
        self.start(required);
    }

    /// Vorgabe des Kontakts. Eine Pflicht gilt auch, wenn sie erst im
    /// Gespräch bekannt wird; `Open` nimmt nur ein `Unknown` zurück.
    pub fn rule(&mut self, rule: Rule) {
        match rule {
            Rule::Required => self.request(true),
            Rule::Unknown => {
                self.start(true);
                self.unsure = true;
            }
            Rule::Open if self.unsure => {
                self.unsure = false;
                // Ein begonnener Austausch läuft weiter.
                if match &self.state {
                    State::Attempt(a) => matches!(a.step, Step::Hello),
                    State::Failed => true,
                    _ => false,
                } {
                    self.release();
                }
            }
            Rule::Open => {}
        }
    }

    fn start(&mut self, required: bool) {
        match self.state {
            State::Off | State::Failed => {
                self.required = required || self.held();
                self.asked = None;
                self.tried = true;
                self.state = Self::attempt().map_or(State::Failed, State::Attempt);
            }
            State::Attempt(_) => self.required |= required,
            State::Secured(_) | State::Mismatch => {}
        }
    }

    /// Der Nutzer spricht bewusst unverschlüsselt weiter, auch wenn noch
    /// keine Antwort da ist. Einmal verschlüsselt, geht das nicht mehr.
    pub fn release(&mut self) {
        if matches!(self.state, State::Failed | State::Attempt(_)) {
            self.required = false;
            self.unsure = false;
            self.state = State::Off;
        }
    }

    /// Anfrage der Gegenseite ablehnen.
    pub fn decline(&mut self) {
        self.asked = None;
        self.declined = true;
    }

    /// Ergebnis des Vergleichs. `code` ist der angezeigte: Eine Antwort auf
    /// einen anderen zählt nicht.
    pub fn compared(&mut self, code: &str, same: bool) {
        let State::Secured(s) = &self.state else {
            return;
        };
        if s.code != code {
            return;
        }
        // Ohne Mikrofon lässt sich nichts vergleichen.
        let waits = self.waits(s);
        if !same {
            self.state = State::Mismatch;
        } else if let State::Secured(s) = &mut self.state
            && !waits
        {
            s.verified = true;
        }
    }

    fn attempt() -> Option<Box<Attempt>> {
        Some(Box::new(Attempt {
            id: random()?,
            step: Step::Hello,
            repeat: Vec::new(),
            age: 0,
        }))
    }

    /// Einmal je Takt, in dem gesendet wird. `load`: Ton des Mikrofons.
    /// `expect`: Die Gegenseite sendet zurzeit Ton.
    pub fn send(&mut self, codec: Codec, load: &[u8], expect: bool) -> Outgoing {
        let held = self.held();
        let waits = matches!(&self.state, State::Secured(s) if self.waits(s));
        match &mut self.state {
            State::Off => {
                // Eine Anfrage der Gegenseite lässt den Ton unverändert.
                self.asked = self.asked.map(|t| t + 1).filter(|t| *t < ASKED_LIMIT);
                Outgoing::Clear
            }
            State::Failed | State::Mismatch => Outgoing::Silence,
            State::Attempt(a) => {
                let at = a.age;
                a.age += 1;
                let (limit, every) = match a.step {
                    Step::Hello if !held => (ASK_LIMIT, HELLO_CLEAR),
                    Step::Hello => (ASK_LIMIT, HELLO_EVERY),
                    _ => (GIVE_UP, HELLO_EVERY),
                };
                if at >= limit {
                    self.state = State::Failed;
                    return Outgoing::Silence;
                }
                let greet = matches!(a.step, Step::Hello | Step::Offer(_) | Step::Accept { .. });
                if greet && at.is_multiple_of(every) {
                    return Outgoing::Packet(hello(codec, &a.id));
                }
                // Um einen Takt versetzt, damit Kennung und Teile sich nicht
                // verdrängen.
                if let Some(p) = pick(&a.repeat, at) {
                    return Outgoing::Packet(p);
                }
                if held {
                    Outgoing::Silence
                } else {
                    Outgoing::Clear
                }
            }
            State::Secured(s) => {
                let at = s.age;
                s.age = s.age.wrapping_add(1);
                if expect {
                    s.quiet = s.quiet.saturating_add(1);
                } else {
                    s.quiet = 0;
                }
                if !s.heard
                    && let Some(p) = pick(&s.repeat, at)
                {
                    return Outgoing::Packet(p);
                }
                let silence;
                let load = if waits {
                    silence = codec.encode(&[0; FRAME]);
                    &silence
                } else {
                    load
                };
                // Scheitert die Verschlüsselung, geht nur Stille hinaus.
                s.sealer
                    .seal(load)
                    .map_or(Outgoing::Silence, Outgoing::Packet)
            }
        }
    }

    pub fn receive(&mut self, codec: Codec, load: &[u8]) -> Received {
        if matches!(self.state, State::Mismatch) {
            return Received::Drop;
        }
        if let State::Secured(s) = &mut self.state {
            return match s.opener.open(load) {
                Some((n, pcm)) => {
                    s.heard = true;
                    s.quiet = 0;
                    Received::Sealed(n, pcm)
                }
                None => Received::Drop,
            };
        }
        if let Some(peer) = read_hello(codec, load) {
            self.greeted(peer);
            return Received::Control;
        }
        if load.starts_with(&MAGIC) {
            self.exchange(load);
            return Received::Control;
        }
        match &self.state {
            // Die Gegenseite sendet jetzt Stille oder schon Verschlüsseltes.
            State::Attempt(a) if !matches!(a.step, Step::Hello) => Received::Drop,
            // Hier abgebrochen, dort schon verschlüsselt: Das wäre lautes
            // Rauschen. Gewöhnlicher Ton hat ganze Blöcke von 10 ms.
            _ if self.tried && !load.len().is_multiple_of(FRAME / 2) => Received::Drop,
            _ => Received::Clear,
        }
    }

    /// Kennung der Gegenseite.
    fn greeted(&mut self, peer: Id) {
        if matches!(self.state, State::Off) {
            if !self.declined {
                self.asked = Some(0);
            }
            return;
        }
        let State::Attempt(a) = &mut self.state else {
            return;
        };
        // Die eigene Kennung kommt zurück (Echotest): keine Gegenseite. Die
        // erste fremde gilt für den ganzen Versuch.
        if !matches!(a.step, Step::Hello) || peer == a.id {
            return;
        }
        a.age = 0;
        if a.id < peer {
            a.step = Step::Offer(Collect::new(2, peer));
        } else if Self::offer(a, peer).is_none() {
            self.state = State::Failed;
        }
    }

    /// Schritt 2 (R): Olm-Schlüssel anbieten, SAS-Schlüssel festlegen.
    fn offer(a: &mut Attempt, peer: Id) -> Option<()> {
        let mut account = Account::new();
        account.generate_one_time_keys(1);
        let once = *account.one_time_keys().values().next()?;
        let sas = Sas::new();
        let mut body = account.curve25519_key().to_bytes().to_vec();
        body.extend_from_slice(once.as_bytes());
        let hash = commitment(&sas.public_key(), &body);
        body.extend_from_slice(hash.as_ref());
        a.repeat = split(2, &a.id, &body);
        a.step = Step::Accept {
            collect: Collect::new(3, peer),
            account: Box::new(account),
            sas,
        };
        Some(())
    }

    fn exchange(&mut self, load: &[u8]) {
        let me = self.identity.clone();
        let me = me.as_deref();
        let State::Attempt(a) = &mut self.state else {
            return;
        };
        let (own, peer, body) = match &mut a.step {
            Step::Hello => return,
            Step::Offer(c) | Step::Accept { collect: c, .. } | Step::Reveal { collect: c, .. } => {
                match c.add(load) {
                    Some(b) => (a.id, c.from, b),
                    None => return,
                }
            }
        };
        let next = match std::mem::replace(&mut a.step, Step::Hello) {
            Step::Hello => None,
            Step::Offer(_) => answer(own, peer, body, me).map(|(step, repeat)| {
                a.step = step;
                a.repeat = repeat;
                a.age = 0;
                None
            }),
            Step::Accept { account, sas, .. } => {
                // Eigene Nachricht 2 steht noch in `repeat` (ein Paket).
                let offer = join(&a.repeat);
                accept(own, peer, *account, sas, &offer, &body, me).map(Some)
            }
            Step::Reveal {
                session,
                sas,
                offer,
                answer,
                sealer,
                ..
            } => reveal(own, peer, *session, sas, &offer, &answer, sealer, &body).map(Some),
        };
        match next {
            Some(Some(s)) => self.state = State::Secured(Box::new(s)),
            Some(None) => {}
            // Ungültig oder manipuliert.
            None => self.state = State::Failed,
        }
    }
}

/// Paket, das in Takt `at` zu wiederholen ist.
fn pick(repeat: &[Vec<u8>], at: u32) -> Option<Vec<u8>> {
    let i = (at % REPEAT_EVERY).checked_sub(1)?;
    // Takt 5 gehört der Kennung.
    let i = match i {
        0..=3 => i,
        4 => return None,
        _ => i - 1,
    };
    repeat.get(i as usize).cloned()
}

/// Inhalt der eigenen Pakete.
fn join(packets: &[Vec<u8>]) -> Vec<u8> {
    packets
        .iter()
        .flat_map(|p| &p[HEAD..HEAD + usize::from(p[HEAD - 1])])
        .copied()
        .collect()
}

fn commitment(sas: &Curve25519PublicKey, keys: &[u8]) -> digest::Digest {
    sha256(&[b"SMC-E2E3 commitment", sas.as_bytes(), keys])
}

/// Was der Vergleichscode festhält: Kennungen, Nachrichten 2 und 3 und aus
/// Nachricht 4 nur der SAS-Schlüssel, auf den R sich vorher festgelegt hat.
///
/// Der Rest von Nachricht 4 gehört nicht hinein: R wählt ihn, wenn beide
/// SAS-Schlüssel schon bekannt sind. Ein dazwischengeschalteter Server könnte
/// ihn sonst so lange variieren, bis beide Seiten denselben Code zeigen. Ihn
/// schützt die Olm-Sitzung, deren Schlüssel hier alle eingehen.
fn transcript(i: &Id, r: &Id, offer: &[u8], answer: &[u8], reveal: &[u8]) -> Option<String> {
    use base64::Engine as _;
    let hash = sha256(&[
        b"SMC-E2E3 transcript",
        i,
        r,
        offer,
        answer,
        reveal.get(..32)?,
    ]);
    let hash = base64::engine::general_purpose::STANDARD.encode(hash);
    Some(format!("SMC-E2E3 SAS|{hash}"))
}

/// Vergleichscode aus dem SAS-Geheimnis.
fn code(own: Sas, theirs: Curve25519PublicKey, info: &str) -> Option<String> {
    let (a, b, c) = own.diffie_hellman(theirs).ok()?.bytes(info).decimals();
    Some(format!("{a} {b} {c}"))
}

/// Was ein Ausweis unterschreibt: Rolle, Kennungen, die Olm-Sitzung und alle
/// bis dahin ausgetauschten Schlüssel. In einem anderen Gespräch oder
/// gegenüber einem Dritten gilt er nicht. `before`: Nachricht 2, bei R auch
/// Nachricht 3.
fn bound(
    role: u8,
    i: &Id,
    r: &Id,
    session: &Session,
    sas: &Curve25519PublicKey,
    before: [&[u8]; 2],
) -> digest::Digest {
    let id = session.session_id();
    let [offer, answer] = before;
    sha256(&[
        b"SMC-E2E3 identity",
        &[role],
        i,
        r,
        id.as_bytes(),
        sas.as_bytes(),
        offer,
        answer,
    ])
}

/// Inhalt der Olm-Nachricht: Tonschlüssel und Ausweis. Ohne Ausweis stehen
/// dort Nullen, damit die Länge nichts verrät.
fn content(base: &[u8; 32], me: Option<&Identity>, bound: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(32 + PROOF));
    out.extend_from_slice(base);
    out.extend_from_slice(&me.map_or([0; PROOF], |i| i.prove(bound)));
    out
}

/// Gegenstück zu [`content`]. Ein ungültiger Ausweis ist ein Fehler.
fn read_content(plain: Vec<u8>, bound: &[u8]) -> Option<(Zeroizing<Vec<u8>>, Option<Key>)> {
    let mut plain = Zeroizing::new(plain);
    if plain.len() != 32 + PROOF {
        return None;
    }
    let proof = plain.split_off(32);
    let key = if proof.iter().all(|b| *b == 0) {
        None
    } else {
        Some(identity::proven(&proof, bound)?)
    };
    Some((plain, key))
}

fn secured(code: String, key: Option<Key>, sealer: Sealer, opener: Opener) -> Secured {
    Secured {
        code,
        verified: false,
        key,
        accepted: false,
        sealer,
        opener,
        repeat: Vec::new(),
        heard: false,
        age: 0,
        quiet: 0,
    }
}

/// Schritt 3 (I): Angebot annehmen, eigenen Tonschlüssel schicken.
fn answer(
    own: Id,
    peer: Id,
    offer: Vec<u8>,
    me: Option<&Identity>,
) -> Option<(Step, Vec<Vec<u8>>)> {
    if offer.len() != 96 {
        return None;
    }
    let base = Zeroizing::new(random::<32>()?);
    let account = Account::new();
    let mut session = account
        .create_outbound_session(
            SessionConfig::version_1(),
            key_at(&offer, 0)?,
            key_at(&offer, 32)?,
        )
        .ok()?;
    let sas = Sas::new();
    let bound = bound(0, &own, &peer, &session, &sas.public_key(), [&offer, &[]]);
    let content = content(&base, me, bound.as_ref());
    let (kind, message) = session.encrypt(content.as_slice()).ok()?.to_parts();
    if kind != 0 {
        return None;
    }
    let mut body = sas.public_key().to_bytes().to_vec();
    body.extend_from_slice(&message);
    let step = Step::Reveal {
        collect: Collect::new(4, peer),
        session: Box::new(session),
        sas,
        offer,
        answer: body.clone(),
        sealer: Sealer::new(KID[0], base.as_slice())?,
    };
    Some((step, split(3, &own, &body)))
}

/// Schritt 4 (R): Sitzung öffnen, SAS-Schlüssel aufdecken, eigenen
/// Tonschlüssel schicken.
fn accept(
    own: Id,
    peer: Id,
    mut account: Account,
    sas: Sas,
    offer: &[u8],
    answer: &[u8],
    me: Option<&Identity>,
) -> Option<Secured> {
    let theirs = key_at(answer, 0)?;
    let OlmMessage::PreKey(m) = OlmMessage::from_parts(0, &answer[32..]).ok()? else {
        return None;
    };
    let r = account
        .create_inbound_session(SessionConfig::version_1(), m.identity_key(), &m)
        .ok()?;
    let mut session = r.session;
    let proof = bound(0, &peer, &own, &session, &theirs, [offer, &[]]);
    let (key, who) = read_content(r.plaintext, proof.as_ref())?;
    let opener = Opener::new(KID[0], &key)?;
    let base = Zeroizing::new(random::<32>()?);
    let proof = bound(1, &peer, &own, &session, &sas.public_key(), [offer, answer]);
    let content = content(&base, me, proof.as_ref());
    let (kind, message) = session.encrypt(content.as_slice()).ok()?.to_parts();
    if kind != 1 {
        return None;
    }
    let mut body = sas.public_key().to_bytes().to_vec();
    body.extend_from_slice(&message);
    let code = code(sas, theirs, &transcript(&peer, &own, offer, answer, &body)?)?;
    Some(Secured {
        repeat: split(4, &own, &body),
        ..secured(code, who, Sealer::new(KID[1], base.as_slice())?, opener)
    })
}

/// Abschluss (I): Festlegung prüfen, Tonschlüssel von R übernehmen.
#[allow(clippy::too_many_arguments)]
fn reveal(
    own: Id,
    peer: Id,
    mut session: Session,
    sas: Sas,
    offer: &[u8],
    answer: &[u8],
    sealer: Sealer,
    body: &[u8],
) -> Option<Secured> {
    let theirs = key_at(body, 0)?;
    if commitment(&theirs, &offer[..64]).as_ref() != &offer[64..] {
        return None;
    }
    let m = OlmMessage::from_parts(1, &body[32..]).ok()?;
    let proof = bound(1, &own, &peer, &session, &theirs, [offer, answer]);
    let (key, who) = read_content(session.decrypt(&m).ok()?, proof.as_ref())?;
    let opener = Opener::new(KID[1], &key)?;
    let code = code(sas, theirs, &transcript(&own, &peer, offer, answer, body)?)?;
    Some(secured(code, who, sealer, opener))
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Codec = Codec::Pcma;

    fn voice() -> Vec<u8> {
        C.encode(&[8_000; FRAME])
    }

    /// Ein Takt in beide Richtungen; `f` ist der Server dazwischen.
    fn step(a: &mut Secure, b: &mut Secure, mut f: impl FnMut(bool, Vec<u8>) -> Option<Vec<u8>>) {
        let v = voice();
        let out = |s: &mut Secure| match s.send(C, &v, true) {
            Outgoing::Clear => v.clone(),
            Outgoing::Silence => C.encode(&[0; FRAME]),
            Outgoing::Packet(p) => p,
        };
        let (x, y) = (out(a), out(b));
        if let Some(x) = f(true, x) {
            b.receive(C, &x);
        }
        if let Some(y) = f(false, y) {
            a.receive(C, &y);
        }
    }

    fn code_of(s: &Secure) -> String {
        match s.state() {
            E2e::Active { code, .. } => code,
            s => panic!("nicht verschlüsselt: {s:?}"),
        }
    }

    fn pair() -> (Secure, Secure) {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        a.request(false);
        b.request(false);
        for _ in 0..120 {
            step(&mut a, &mut b, |_, p| Some(p));
        }
        (a, b)
    }

    #[test]
    fn kennung_ist_stille() {
        for codec in [Codec::Pcma, Codec::Pcmu] {
            let id = random().unwrap();
            let h = hello(codec, &id);
            assert_eq!(read_hello(codec, &h), Some(id));
            assert!(codec.decode(&h).iter().all(|s| s.abs() <= 8));
            // Gewöhnliche Stille und umgewandelter Ton sind keine Kennung.
            assert_eq!(read_hello(codec, &codec.encode(&[0; FRAME])), None);
            let other = match codec {
                Codec::Pcma => Codec::Pcmu,
                Codec::Pcmu => Codec::Pcma,
            };
            assert_eq!(read_hello(other, &other.encode(&codec.decode(&h))), None);
        }
    }

    /// Beide haben denselben Code. Beide Rollen
    /// kommen vor (zufällige Kennungen).
    #[test]
    fn beide_haben_denselben_code() {
        let mut codes = std::collections::HashSet::new();
        for _ in 0..16 {
            let (mut a, mut b) = pair();
            let code = code_of(&a);
            assert_eq!(code, code_of(&b));
            assert!(codes.insert(code.clone()), "Code wiederholt");
            assert_eq!(code.split(' ').filter(|p| p.len() == 4).count(), 3);
            // Ton in beide Richtungen, nie lesbar.
            let v = voice();
            for _ in 0..2 {
                let Outgoing::Packet(p) = a.send(C, &v, true) else {
                    panic!()
                };
                assert!(!p.windows(8).any(|w| w == &v[..8]));
                assert!(matches!(b.receive(C, &p), Received::Sealed(_, x) if x == v));
                std::mem::swap(&mut a, &mut b);
            }
        }
    }

    #[test]
    fn verluste_beim_austausch() {
        for seed in 0..20u32 {
            let (mut a, mut b) = (Secure::new(), Secure::new());
            a.request(true);
            b.request(true);
            let mut n = seed;
            for _ in 0..350 {
                step(&mut a, &mut b, |_, p| {
                    n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    ((n >> 16) % 10 >= 3).then_some(p)
                });
            }
            assert_eq!(code_of(&a), code_of(&b), "Ablauf {seed}");
        }
    }

    /// Gewöhnliches Telefon: kein Rauschen, danach klares Ergebnis. Auch nach
    /// einer freiwilligen Anfrage gibt es kein Ausweichen von selbst.
    #[test]
    fn gegenseite_kann_es_nicht() {
        for required in [false, true] {
            let mut a = Secure::new();
            a.request(required);
            assert_eq!(a.state(), E2e::Pending { held: required });
            let v = voice();
            for _ in 0..=ASK_LIMIT {
                match a.send(C, &v, true) {
                    Outgoing::Clear => assert!(!required, "Mikrofon trotz Pflicht"),
                    Outgoing::Silence => {}
                    Outgoing::Packet(p) => {
                        assert!(C.decode(&p).iter().all(|s| s.abs() <= 8), "hörbar");
                    }
                }
                assert_eq!(a.receive(C, &v), Received::Clear);
            }
            for _ in 0..100 {
                assert_eq!(a.state(), E2e::Failed);
                assert_eq!(a.send(C, &v, true), Outgoing::Silence);
            }
            // Ein neuer Versuch schaltet das Mikrofon nicht wieder ein.
            a.request(false);
            assert_eq!(a.state(), E2e::Pending { held: true });
            assert_ne!(a.send(C, &v, true), Outgoing::Clear);
            a.release();
            assert_eq!(a.state(), E2e::Off);
            assert_eq!(a.send(C, &v, true), Outgoing::Clear);
        }
    }

    /// Ein gestörter Austausch nach einer freiwilligen Anfrage: Stille, bis
    /// der Nutzer entscheidet.
    #[test]
    fn gestoert_bleibt_still() {
        let (mut failed, v) = (0, voice());
        for kind in 2..=4u8 {
            let (mut a, mut b) = (Secure::new(), Secure::new());
            a.request(false);
            b.request(false);
            for _ in 0..2 * GIVE_UP {
                step(&mut a, &mut b, |_, mut p| {
                    if p.starts_with(&MAGIC) && p[8] == kind {
                        p[HEAD + 40] ^= 1;
                    }
                    Some(p)
                });
            }
            for s in [&mut a, &mut b] {
                if s.state() == E2e::Failed {
                    failed += 1;
                    assert_eq!(s.send(C, &v, true), Outgoing::Silence);
                    s.release();
                    assert_eq!(s.send(C, &v, true), Outgoing::Clear);
                } else {
                    assert_ne!(s.send(C, &v, true), Outgoing::Clear);
                }
            }
        }
        assert!(failed >= 3, "{failed}");
    }

    /// Fremde Kennungen, auch ständig neue, ändern ohne Zustimmung nichts am
    /// eigenen Ton und beginnen keinen Austausch.
    #[test]
    fn fremde_anfrage_aendert_nichts() {
        let (mut s, v) = (Secure::new(), voice());
        for n in 0..500u64 {
            s.receive(C, &hello(C, &n.to_be_bytes()));
            for p in split(2 + (n % 3) as u8, &n.to_be_bytes(), &[7; 96]) {
                s.receive(C, &p);
            }
            assert_eq!(s.state(), E2e::Asked);
            assert_eq!(s.send(C, &v, true), Outgoing::Clear);
            assert_eq!(s.receive(C, &v), Received::Clear);
        }
        // Die Anfrage erlischt von selbst.
        for _ in 0..ASKED_LIMIT {
            assert_eq!(s.send(C, &v, true), Outgoing::Clear);
        }
        assert_eq!(s.state(), E2e::Off);
        // Abgelehnt: keine weitere Rückfrage in diesem Gespräch.
        s.receive(C, &hello(C, &[1; 8]));
        s.decline();
        s.receive(C, &hello(C, &[2; 8]));
        assert_eq!(s.state(), E2e::Off);
        // Je eigener Anfrage ein Versuch; danach beginnt keine Kennung einen
        // neuen.
        s.request(false);
        s.receive(C, &hello(C, &[0xff; 8]));
        for n in 0..=u64::from(GIVE_UP) {
            s.receive(C, &hello(C, &n.to_be_bytes()));
            s.send(C, &v, true);
        }
        assert_eq!(s.state(), E2e::Failed);
        s.receive(C, &hello(C, &[3; 8]));
        assert_eq!(s.state(), E2e::Failed);
        assert_eq!(s.send(C, &v, true), Outgoing::Silence);
    }

    /// Zustimmen genügt: Die Gegenseite fragt noch.
    #[test]
    fn anfrage_und_zustimmung() {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        a.request(false);
        for _ in 0..200 {
            step(&mut a, &mut b, |_, p| Some(p));
        }
        assert_eq!(a.state(), E2e::Pending { held: false });
        assert_eq!(b.state(), E2e::Asked);
        b.request(false);
        for _ in 0..120 {
            step(&mut a, &mut b, |_, p| Some(p));
        }
        assert_eq!(code_of(&a), code_of(&b));
    }

    /// Was für den Kontakt gilt: Unbekannt hält das Mikrofon an, eine spät
    /// erkannte Pflicht wird nicht abgeschwächt.
    #[test]
    fn vorgabe_des_kontakts() {
        let v = voice();
        let silent = |s: &mut Secure| {
            (0..50).all(|_| match s.send(C, &v, true) {
                Outgoing::Clear => false,
                Outgoing::Silence => true,
                Outgoing::Packet(p) => read_hello(C, &p).is_some(),
            })
        };
        // Unbekannt, dann frei: auch nach einem Fehlschlag wieder Ton.
        for wait in [0, 2 * ASK_LIMIT] {
            let mut s = Secure::new();
            s.rule(Rule::Unknown);
            assert!(silent(&mut s) && s.state().held());
            for _ in 0..wait {
                s.send(C, &v, true);
            }
            assert_eq!(s.state() == E2e::Failed, wait > 0);
            s.rule(Rule::Open);
            assert_eq!(s.state(), E2e::Off);
            assert_eq!(s.send(C, &v, true), Outgoing::Clear);
        }
        // Unbekannt, dann Pflicht; `Open` nimmt sie nicht zurück.
        let mut s = Secure::new();
        s.rule(Rule::Unknown);
        s.rule(Rule::Required);
        s.rule(Rule::Open);
        s.request(false);
        assert!(silent(&mut s));
        assert_eq!(s.state(), E2e::Pending { held: true });
        // Gesperrt bewusst ohne gesprochen, danach Pflicht erkannt.
        let mut s = Secure::new();
        s.rule(Rule::Unknown);
        s.release();
        assert_eq!(s.send(C, &v, true), Outgoing::Clear);
        s.rule(Rule::Required);
        assert!(silent(&mut s));
        // Eine Anfrage des Nutzers hebt `Open` nicht auf.
        let mut s = Secure::new();
        s.rule(Rule::Unknown);
        s.request(false);
        s.rule(Rule::Open);
        assert!(silent(&mut s));
    }

    /// Erst die Bestätigung macht aus „verschlüsselt“ „geprüft“. Bis dahin
    /// läuft der verschlüsselte Ton, auch bei Pflicht: Der Code wird
    /// vorgelesen.
    #[test]
    fn code_bestaetigen() {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        a.rule(Rule::Required);
        b.rule(Rule::Required);
        for _ in 0..120 {
            step(&mut a, &mut b, |_, p| Some(p));
        }
        let code = code_of(&a);
        let state = |verified| E2e::Active {
            code: code.clone(),
            verified,
            peer: Peer::Unchecked,
            held: false,
        };
        assert_eq!(a.state(), state(false));
        assert!(matches!(a.send(C, &voice(), true), Outgoing::Packet(_)));
        // Eine Antwort auf einen anderen Code zählt nicht.
        a.compared("1 2 3", true);
        a.compared("1 2 3", false);
        assert_eq!(a.state(), state(false));
        a.compared(&code, true);
        assert_eq!(a.state(), state(true));
        assert_eq!(b.state(), state(false));
    }

    /// Abweichender Code: kein Ton mehr hinaus oder herein, endgültig.
    #[test]
    fn code_weicht_ab() {
        let (mut a, mut b) = pair();
        let code = code_of(&a);
        a.compared(&code, false);
        for _ in 0..3 {
            assert_eq!(a.state(), E2e::Mismatch);
            assert_eq!(a.send(C, &voice(), true), Outgoing::Silence);
            let Outgoing::Packet(p) = b.send(C, &voice(), true) else {
                panic!()
            };
            assert_eq!(a.receive(C, &p), Received::Drop);
            assert_eq!(a.receive(C, &voice()), Received::Drop);
            a.release();
            a.request(false);
            a.rule(Rule::Open);
            a.compared(&code, true);
        }
    }

    /// Bricht nur eine Seite ab, hört sie den verschlüsselten Ton der anderen
    /// nicht als Rauschen.
    #[test]
    fn einseitiger_abbruch_ohne_rauschen() {
        let (_, mut b) = pair();
        let mut a = Secure::new();
        a.request(false);
        a.release();
        for _ in 0..300 {
            let Outgoing::Packet(p) = b.send(C, &voice(), true) else {
                panic!()
            };
            assert_eq!(a.receive(C, &p), Received::Drop);
        }
        assert_eq!(a.receive(C, &voice()), Received::Clear);
    }

    /// Nur was [`split`] erzeugt, wird zusammengesetzt.
    #[test]
    fn teile_streng_geprueft() {
        let from = [5; 8];
        let body: Vec<u8> = (0..200u8).collect();
        let good = split(3, &from, &body);
        assert_eq!(good.len(), 2);
        let feed = |parts: &[Vec<u8>]| {
            let mut c = Collect::new(3, from);
            parts.iter().fold(None, |done, p| c.add(p).or(done))
        };
        let with = |i: usize, f: &dyn Fn(&mut Vec<u8>)| {
            let mut v = good.clone();
            f(&mut v[i]);
            v
        };
        assert_eq!(feed(&good), Some(body.clone()));
        let bad: [(&str, Vec<Vec<u8>>); 11] = [
            ("zu kurz", with(1, &|p| p.truncate(FRAME - 1))),
            ("zu lang", with(1, &|p| p.push(0))),
            ("len > PART", with(0, &|p| p[19] = PART as u8 + 1)),
            ("len = 0", with(1, &|p| p[19] = 0)),
            ("kurzes Teil in der Mitte", with(0, &|p| p[19] -= 1)),
            ("Reste hinter dem Ende", with(1, &|p| p[FRAME - 1] = 1)),
            ("andere Anzahl", with(1, &|p| p[18] = 3)),
            ("zu viele Teile", with(1, &|p| p[18] = PARTS_MAX as u8 + 1)),
            ("Nummer außerhalb", with(1, &|p| p[17] = 2)),
            ("anderer Absender", with(1, &|p| p[9] ^= 1)),
            ("andere Art", with(1, &|p| p[8] = 4)),
        ];
        for (what, parts) in bad {
            assert_eq!(feed(&parts), None, "{what}");
        }
        // Ein abweichendes Duplikat ersetzt das erste nicht.
        let mut twice = with(0, &|p| p[HEAD] ^= 1);
        twice.insert(0, good[0].clone());
        assert_eq!(feed(&twice), Some(body));
    }

    /// Echotest: Die eigene Kennung ist keine Gegenseite.
    #[test]
    fn eigenes_echo() {
        let mut a = Secure::new();
        a.request(false);
        for _ in 0..=ASK_LIMIT {
            if let Outgoing::Packet(p) = a.send(C, &voice(), true) {
                a.receive(C, &p);
            }
        }
        assert_eq!(a.state(), E2e::Failed);
    }

    /// Umgewandelter Ton (A-law → µ-law → A-law): Die leise Kennung übersteht
    /// das, der Austausch nicht. Das Ergebnis ist klar, und Reste des
    /// Austauschs sind nicht zu hören.
    #[test]
    fn server_wandelt_um() {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        a.request(false);
        b.request(false);
        let u = Codec::Pcmu;
        for _ in 0..2 * GIVE_UP {
            step(&mut a, &mut b, |_, p| {
                Some(C.encode(&u.decode(&u.encode(&C.decode(&p)))))
            });
        }
        assert_eq!(a.state(), E2e::Failed);
        assert_eq!(b.state(), E2e::Failed);
    }

    /// Ein Server, der mit beiden Seiten eigene Schlüssel aushandelt, fällt
    /// durch verschiedene Codes auf.
    #[test]
    fn server_schaltet_sich_dazwischen() {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        let (mut to_a, mut to_b) = (Secure::new(), Secure::new());
        for s in [&mut a, &mut b, &mut to_a, &mut to_b] {
            s.request(false);
        }
        for _ in 0..120 {
            step(&mut a, &mut to_a, |_, p| Some(p));
            step(&mut to_b, &mut b, |_, p| Some(p));
        }
        assert_ne!(code_of(&a), code_of(&b));
    }

    /// Gespräch mit Ausweisen; `None`: gesperrt. `known`: was je Seite
    /// gespeichert ist.
    fn meet(
        ids: [Option<&Arc<Identity>>; 2],
        known: [Option<Vec<Key>>; 2],
        mut f: impl FnMut(bool, Vec<u8>) -> Option<Vec<u8>>,
    ) -> (Secure, Secure) {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        let [ka, kb] = known;
        a.identify(ids[0].cloned(), ka);
        b.identify(ids[1].cloned(), kb);
        a.request(false);
        b.request(false);
        for _ in 0..120 {
            step(&mut a, &mut b, &mut f);
        }
        (a, b)
    }

    fn seen(s: &Secure) -> (bool, Peer, bool) {
        match s.state() {
            E2e::Active {
                verified,
                peer,
                held,
                ..
            } => (verified, peer, held),
            s => panic!("nicht verschlüsselt: {s:?}"),
        }
    }

    /// Kommt der Ton von `a` bei `b` an (sonst nur Stille)?
    fn heard(a: &mut Secure, b: &mut Secure) -> bool {
        let v = voice();
        let Outgoing::Packet(p) = a.send(C, &v, true) else {
            panic!("nicht verschlüsselt")
        };
        match b.receive(C, &p) {
            Received::Sealed(_, x) if x == v => true,
            Received::Sealed(_, x) => {
                assert_eq!(x, C.encode(&[0; FRAME]));
                false
            }
            r => panic!("{r:?}"),
        }
    }

    /// Beide haben sich gescannt: geprüft ohne Codevergleich, in beiden
    /// Rollen.
    #[test]
    fn gespeicherter_schluessel_prueft_von_selbst() {
        for _ in 0..12 {
            let (x, y) = (
                Arc::new(Identity::generate()),
                Arc::new(Identity::generate()),
            );
            let known = [Some(vec![[1; 32], y.key()]), Some(vec![x.key()])];
            let (mut a, mut b) = meet([Some(&x), Some(&y)], known, |_, p| Some(p));
            assert_eq!(seen(&a), (true, Peer::Known, false));
            assert_eq!(seen(&b), (true, Peer::Known, false));
            assert_eq!((a.peer_key(), b.peer_key()), (Some(y.key()), Some(x.key())));
            assert!(heard(&mut a, &mut b) && heard(&mut b, &mut a));
            // Ein gemeldeter abweichender Code zählt trotzdem.
            let code = code_of(&a);
            a.compared(&code, false);
            assert_eq!(a.state(), E2e::Mismatch);
        }
    }

    /// Anderer Schlüssel oder gar keiner: Das Mikrofon bleibt aus, bis der
    /// Nutzer entscheidet; geprüft ist danach erst nach dem Codevergleich.
    #[test]
    fn anderer_oder_fehlender_schluessel_haelt_das_mikrofon_an() {
        let (x, y) = (
            Arc::new(Identity::generate()),
            Arc::new(Identity::generate()),
        );
        for (peer, want) in [(Some(&y), Peer::Other), (None, Peer::Missing)] {
            let known = [Some(vec![[1; 32]]), Some(Vec::new())];
            let (mut a, mut b) = meet([Some(&x), peer], known, |_, p| Some(p));
            assert_eq!(seen(&a), (false, want, true));
            assert_eq!(seen(&b), (false, Peer::New, false));
            assert!(!heard(&mut a, &mut b), "Mikrofon trotz {want:?}");
            let code = code_of(&a);
            // Vorgabe, neuer Wunsch und Bestätigung heben es nicht auf.
            a.rule(Rule::Open);
            a.request(false);
            a.release();
            a.compared(&code, true);
            a.proceed("1 2 3");
            assert_eq!(seen(&a), (false, want, true));
            a.proceed(&code);
            assert_eq!(seen(&a), (false, want, false));
            assert!(heard(&mut a, &mut b));
            a.compared(&code, true);
            assert_eq!(seen(&a), (true, want, false));
        }
    }

    /// Gesperrt angenommen: Die gespeicherten Schlüssel sind erst später
    /// lesbar und gelten dann sofort. Sperren mitten im Gespräch nimmt das
    /// Ergebnis nicht zurück.
    #[test]
    fn schluessel_erst_nach_dem_entsperren_lesbar() {
        let (x, y) = (
            Arc::new(Identity::generate()),
            Arc::new(Identity::generate()),
        );
        for (key, want) in [(y.key(), Peer::Known), ([1; 32], Peer::Other)] {
            let (mut a, mut b) = meet([None, Some(&y)], [None, None], |_, p| Some(p));
            assert_eq!(seen(&a), (false, Peer::Unchecked, false));
            a.identify(Some(Arc::clone(&x)), Some(vec![key]));
            assert_eq!(seen(&a), (want == Peer::Known, want, want == Peer::Other));
            assert_eq!(heard(&mut a, &mut b), want == Peer::Known);
            a.identify(None, None);
            assert_eq!(seen(&a).1, want);
        }
    }

    /// Der Server handelt mit beiden Seiten eigene Schlüssel aus, obwohl sie
    /// sich gespeichert haben. Weder sein eigener Ausweis noch gar keiner
    /// hilft ihm; die Mikrofone bleiben aus.
    #[test]
    fn server_dazwischen_faellt_am_schluessel_auf() {
        let (x, y) = (
            Arc::new(Identity::generate()),
            Arc::new(Identity::generate()),
        );
        for own in [Some(Arc::new(Identity::generate())), None] {
            for (me, other) in [(&x, &y), (&y, &x)] {
                let known = [Some(vec![other.key()]), None];
                let (mut a, mut m) = meet([Some(me), own.as_ref()], known, |_, p| Some(p));
                let (verified, _, held) = seen(&a);
                assert!(!verified && held);
                assert!(!heard(&mut a, &mut m));
            }
        }
    }

    /// Ein echter Ausweis aus einem Gespräch gilt in keinem anderen und nicht
    /// in der anderen Rolle.
    #[test]
    fn ausweis_gilt_nur_fuer_dieses_gespraech() {
        let i = Identity::generate();
        let (a, b, offer) = ([1; 8], [2; 8], [3u8; 96]);
        let session = || {
            let mut bob = Account::new();
            bob.generate_one_time_keys(1);
            let once = *bob.one_time_keys().values().next().unwrap();
            Account::new()
                .create_outbound_session(SessionConfig::version_1(), bob.curve25519_key(), once)
                .unwrap()
        };
        let (s, sas) = (session(), Sas::new().public_key());
        let good = bound(0, &a, &b, &s, &sas, [&offer, &[]]);
        let msg = || content(&[9; 32], Some(&i), good.as_ref()).to_vec();
        let read = |b: digest::Digest| read_content(msg(), b.as_ref()).map(|(_, k)| k);
        assert_eq!(read(good), Some(Some(i.key())));
        for (what, other) in [
            ("Rolle", bound(1, &a, &b, &s, &sas, [&offer, &[]])),
            ("Kennung", bound(0, &a, &[7; 8], &s, &sas, [&offer, &[]])),
            ("Sitzung", bound(0, &a, &b, &session(), &sas, [&offer, &[]])),
            (
                "SAS-Schlüssel",
                bound(0, &a, &b, &s, &Sas::new().public_key(), [&offer, &[]]),
            ),
            ("Angebot", bound(0, &a, &b, &s, &sas, [&[4; 96], &[]])),
            ("Antwort", bound(0, &a, &b, &s, &sas, [&offer, &[1]])),
        ] {
            assert_eq!(read(other), None, "{what}");
        }
        for n in [0, 32, 127, 129] {
            assert!(read_content(vec![0; n], &[]).is_none(), "{n}");
        }
    }

    /// Der Server als R gegenüber A: Kennt er A's SAS-Schlüssel, ist der Code
    /// festgelegt. Sonst probierte er Fassungen von Nachricht 4 durch, bis er
    /// zu dem der anderen Seite passt.
    #[test]
    fn code_steht_vor_der_letzten_nachricht_fest() {
        let mut a = Secure::new();
        a.request(false);
        let State::Attempt(x) = &a.state else {
            panic!()
        };
        let (id, server) = (x.id, [0xff; 8]);
        // Angebot des Servers.
        let mut account = Account::new();
        account.generate_one_time_keys(1);
        let once = *account.one_time_keys().values().next().unwrap();
        let sas = Sas::new();
        let sas_key = sas.public_key().to_bytes();
        let mut offer = account.curve25519_key().to_bytes().to_vec();
        offer.extend_from_slice(once.as_bytes());
        let hash = commitment(&sas.public_key(), &offer);
        offer.extend_from_slice(hash.as_ref());
        a.receive(C, &hello(C, &server));
        for p in split(2, &server, &offer) {
            a.receive(C, &p);
        }
        let State::Attempt(x) = &a.state else {
            panic!()
        };
        let answer = join(&x.repeat);
        let OlmMessage::PreKey(m) = OlmMessage::from_parts(0, &answer[32..]).unwrap() else {
            panic!()
        };
        let config = SessionConfig::version_1();
        let mut session = account
            .create_inbound_session(config, m.identity_key(), &m)
            .unwrap()
            .session;
        let secret = sas.diffie_hellman(key_at(&answer, 0).unwrap()).unwrap();
        // Viele gültige Fassungen der letzten Nachricht.
        let mut codes = std::collections::HashSet::new();
        let mut last = Vec::new();
        for n in 0..50 {
            last = sas_key.to_vec();
            last.extend_from_slice(
                &session
                    .encrypt(content(&[n; 32], None, &[]).as_slice())
                    .unwrap()
                    .to_parts()
                    .1,
            );
            let info = transcript(&id, &server, &offer, &answer, &last).unwrap();
            codes.insert(secret.bytes(&info).decimals());
        }
        assert_eq!(codes.len(), 1, "Code nachträglich wählbar");
        for p in split(4, &server, &last) {
            a.receive(C, &p);
        }
        let State::Secured(s) = &a.state else {
            panic!()
        };
        let (x, y, z) = codes.into_iter().next().unwrap();
        assert_eq!(s.code, format!("{x} {y} {z}"));
    }

    /// Jedes veränderte Byte im Austausch verhindert die Verschlüsselung
    /// oder führt zu verschiedenen Codes.
    #[test]
    fn veraenderter_austausch() {
        for kind in 2..=4u8 {
            for at in [0, 31, 32, 63, 64, 95, 120] {
                let (mut a, mut b) = (Secure::new(), Secure::new());
                a.request(false);
                b.request(false);
                for _ in 0..120 {
                    step(&mut a, &mut b, |_, mut p| {
                        if p.starts_with(&MAGIC) && p[8] == kind && p[17] == 0 {
                            p[HEAD + at] ^= 1;
                        }
                        Some(p)
                    });
                }
                if let (E2e::Active { code: x, .. }, E2e::Active { code: y, .. }) =
                    (a.state(), b.state())
                {
                    assert_ne!(x, y, "{kind}/{at}");
                }
            }
        }
    }

    /// Nach dem Einschalten zählt nur echter Ton: nichts Lesbares, nichts
    /// Wiederholtes, nichts Zurückgeworfenes, kein neuer Austausch.
    #[test]
    fn nur_echter_ton() {
        let (mut a, mut b) = pair();
        let v = voice();
        let Outgoing::Packet(p) = a.send(C, &v, true) else {
            panic!()
        };
        assert!(matches!(b.receive(C, &p), Received::Sealed(..)));
        assert_eq!(b.receive(C, &p), Received::Drop, "wiederholt");
        assert_eq!(a.receive(C, &p), Received::Drop, "zurückgeworfen");
        let Outgoing::Packet(mut p) = a.send(C, &v, true) else {
            panic!()
        };
        *p.last_mut().unwrap() ^= 1;
        assert_eq!(b.receive(C, &p), Received::Drop, "verändert");
        let code = code_of(&b);
        assert_eq!(b.receive(C, &v), Received::Drop, "lesbar");
        assert_eq!(b.receive(C, &hello(C, &[7; 8])), Received::Drop);
        b.request(false);
        b.release();
        assert_eq!(code_of(&b), code);
        // Kommt nichts Gültiges mehr, wird das gemeldet, aber nie lesbar
        // gesendet. Gehalten zählt nicht.
        for _ in 0..BROKEN_AFTER {
            assert!(matches!(b.send(C, &v, false), Outgoing::Packet(x) if x != v));
        }
        assert_eq!(code_of(&b), code);
        for _ in 0..BROKEN_AFTER {
            assert!(matches!(b.send(C, &v, true), Outgoing::Packet(x) if x != v));
        }
        assert_eq!(b.state(), E2e::Broken { code: code.clone() });
        let Outgoing::Packet(p) = a.send(C, &v, true) else {
            panic!()
        };
        b.receive(C, &p);
        assert_eq!(code_of(&b), code);
    }

    /// Begrenztes Fuzzing: Veränderte echte und beliebige Pakete in jedem
    /// Schritt führen nie zu Absturz, lesbarem Ton nach einer Pflicht oder
    /// einer Verschlüsselung mit gleichem Code trotz fremder Schlüssel.
    #[test]
    fn beliebige_eingaben() {
        let mut n = 1u64;
        let mut next = || {
            // xorshift64: wiederholbar.
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            (n >> 24) as usize
        };
        let v = voice();
        for round in 0..400 {
            let (mut a, mut b) = (Secure::new(), Secure::new());
            a.request(true);
            b.request(true);
            let mut seen: Vec<Vec<u8>> = vec![hello(C, &[0; 8])];
            for _ in 0..80 {
                step(&mut a, &mut b, |_, p| {
                    if p.starts_with(&MAGIC) || read_hello(C, &p).is_some() {
                        seen.push(p.clone());
                    }
                    // Manche Runden ganz ohne echten Austausch.
                    (round % 3 != 0).then_some(p)
                });
                for s in [&mut a, &mut b] {
                    let mut p = match next() % 4 {
                        0 => (0..next() % 400).map(|_| next() as u8).collect(),
                        _ => seen[next() % seen.len()].clone(),
                    };
                    for _ in 0..next() % 4 {
                        if !p.is_empty() {
                            // Bevorzugt der Kopf.
                            let end = if next() % 2 == 0 { HEAD } else { p.len() };
                            let at = next() % end.min(p.len());
                            p[at] = next() as u8;
                        }
                    }
                    if next() % 8 == 0 {
                        p.truncate(next() % (p.len() + 1));
                    }
                    s.receive(C, &p);
                    assert_ne!(s.send(C, &v, true), Outgoing::Clear);
                    if let State::Attempt(x) = &s.state
                        && let Step::Offer(c)
                        | Step::Accept { collect: c, .. }
                        | Step::Reveal { collect: c, .. } = &x.step
                    {
                        assert!(c.parts.len() <= PARTS_MAX);
                        assert!(c.parts.iter().flatten().all(|p| p.len() <= PART));
                    }
                }
            }
            if round % 3 == 0 {
                assert!(!matches!(a.state(), E2e::Active { .. }));
            }
        }
    }
}
