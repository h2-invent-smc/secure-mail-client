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
//! Ablauf (I: kleinere Kennung, R: größere):
//! 1. beide: Kennung
//! 2. R → I: Olm-Schlüssel, Festlegung auf den SAS-Schlüssel
//! 3. I → R: SAS-Schlüssel, Olm-Nachricht mit dem Tonschlüssel von I
//! 4. R → I: SAS-Schlüssel, Olm-Nachricht mit dem Tonschlüssel von R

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

/// Stand der Ende-zu-Ende-Verschlüsselung.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum E2e {
    #[default]
    Off,
    /// Gegenseite wird gefragt oder Schlüssel werden getauscht.
    Pending,
    /// Verschlüsselt; den Code vergleichen beide im Gespräch.
    Active { code: String },
    /// Gegenseite kann es nicht, oder der Austausch schlug fehl. `waiting`:
    /// Das Mikrofon bleibt aus, bis der Nutzer entscheidet.
    Failed { waiting: bool },
    /// War verschlüsselt, jetzt kommt kein gültiger Ton mehr an.
    Broken { code: String },
}

const MAGIC: [u8; 8] = *b"SMC-E2E1";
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
const REPEAT_EVERY: u32 = 10;
/// Ohne Ergebnis nach 8 s: aufgeben.
const GIVE_UP: u32 = 400;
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

    /// Vollständige Nachricht, sobald alle Teile da sind.
    fn add(&mut self, load: &[u8]) -> Option<Vec<u8>> {
        let (head, data) = (load.get(..HEAD)?, load.get(HEAD..)?);
        if head[8] != self.kind || head[9..17] != self.from {
            return None;
        }
        let (i, n, len) = (
            usize::from(head[17]),
            usize::from(head[18]),
            usize::from(head[19]),
        );
        if n == 0 || n > PARTS_MAX || i >= n {
            return None;
        }
        if self.parts.len() != n {
            self.parts = vec![None; n];
        }
        self.parts[i] = Some(data.get(..len)?.to_vec());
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
    /// Kein unverschlüsselter Ton vom Mikrofon, auch nicht nach einem
    /// Fehlschlag.
    required: bool,
    /// Kennung der Gegenseite im letzten Versuch: Verspätete Pakete davon
    /// beginnen keinen neuen.
    last_peer: Option<Id>,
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
            last_peer: None,
        }
    }

    pub fn state(&self) -> E2e {
        match &self.state {
            State::Off => E2e::Off,
            State::Attempt(_) => E2e::Pending,
            State::Secured(s) if s.quiet >= BROKEN_AFTER => E2e::Broken {
                code: s.code.clone(),
            },
            // R weiß erst mit dem ersten Paket, dass I so weit ist.
            State::Secured(s) if !s.heard => E2e::Pending,
            State::Secured(s) => E2e::Active {
                code: s.code.clone(),
            },
            State::Failed => E2e::Failed {
                waiting: self.required,
            },
        }
    }

    /// Verschlüsselung anfragen. `required`: Bis sie steht, bleibt das
    /// Mikrofon aus.
    pub fn request(&mut self, required: bool) {
        match self.state {
            State::Off | State::Failed => {
                self.required |= required;
                self.state = Self::attempt().map_or(State::Failed, State::Attempt);
            }
            State::Attempt(_) => self.required |= required,
            State::Secured(_) => {}
        }
    }

    /// Der Nutzer spricht nach einem Fehlschlag unverschlüsselt weiter.
    pub fn release(&mut self) {
        if matches!(self.state, State::Failed) {
            self.required = false;
            self.state = State::Off;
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
        match &mut self.state {
            State::Off => Outgoing::Clear,
            State::Failed if self.required => Outgoing::Silence,
            State::Failed => Outgoing::Clear,
            State::Attempt(a) => {
                let at = a.age;
                a.age += 1;
                if at >= GIVE_UP {
                    self.state = State::Failed;
                    return Outgoing::Silence;
                }
                let greet = matches!(a.step, Step::Hello | Step::Offer(_) | Step::Accept { .. });
                if greet && at.is_multiple_of(HELLO_EVERY) {
                    return Outgoing::Packet(hello(codec, &a.id));
                }
                // Um einen Takt versetzt, damit Kennung und Teile sich nicht
                // verdrängen.
                if let Some(p) = pick(&a.repeat, at) {
                    return Outgoing::Packet(p);
                }
                if matches!(a.step, Step::Hello) && !self.required {
                    Outgoing::Clear
                } else {
                    Outgoing::Silence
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
                // Scheitert die Verschlüsselung, geht nur Stille hinaus.
                s.sealer
                    .seal(load)
                    .map_or(Outgoing::Silence, Outgoing::Packet)
            }
        }
    }

    pub fn receive(&mut self, codec: Codec, load: &[u8]) -> Received {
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
            _ => Received::Clear,
        }
    }

    /// Kennung der Gegenseite.
    fn greeted(&mut self, peer: Id) {
        if matches!(self.state, State::Off | State::Failed) && self.last_peer != Some(peer) {
            // Die Gegenseite fragt: ohne Rückfrage mitmachen, denn es wird nur
            // sicherer.
            self.state = Self::attempt().map_or(State::Failed, State::Attempt);
        }
        let State::Attempt(a) = &mut self.state else {
            return;
        };
        // Die eigene Kennung kommt zurück (Echotest): keine Gegenseite.
        if !matches!(a.step, Step::Hello) || peer == a.id {
            return;
        }
        self.last_peer = Some(peer);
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
            Step::Offer(_) => answer(own, peer, body).map(|(step, repeat)| {
                a.step = step;
                a.repeat = repeat;
                a.age = 0;
                None
            }),
            Step::Accept { account, sas, .. } => {
                // Eigene Nachricht 2 steht noch in `repeat` (ein Paket).
                let offer = join(&a.repeat);
                accept(own, peer, *account, sas, &offer, &body).map(Some)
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
    sha256(&[b"SMC-E2E1 commitment", sas.as_bytes(), keys])
}

/// Vergleichscode über den ganzen Austausch.
fn code(own: Sas, theirs: Curve25519PublicKey, i: &Id, r: &Id, msgs: [&[u8]; 3]) -> Option<String> {
    use base64::Engine as _;
    let hash = sha256(&[b"SMC-E2E1 transcript", i, r, msgs[0], msgs[1], msgs[2]]);
    let info = format!(
        "SMC-E2E1 SAS|{}",
        base64::engine::general_purpose::STANDARD.encode(hash)
    );
    let (a, b, c) = own.diffie_hellman(theirs).ok()?.bytes(&info).decimals();
    Some(format!("{a} {b} {c}"))
}

fn secured(code: String, sealer: Sealer, opener: Opener) -> Secured {
    Secured {
        code,
        sealer,
        opener,
        repeat: Vec::new(),
        heard: false,
        age: 0,
        quiet: 0,
    }
}

/// Schritt 3 (I): Angebot annehmen, eigenen Tonschlüssel schicken.
fn answer(own: Id, peer: Id, offer: Vec<u8>) -> Option<(Step, Vec<Vec<u8>>)> {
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
    let (kind, message) = session.encrypt(base.as_slice()).ok()?.to_parts();
    if kind != 0 {
        return None;
    }
    let sas = Sas::new();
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
) -> Option<Secured> {
    let theirs = key_at(answer, 0)?;
    let OlmMessage::PreKey(m) = OlmMessage::from_parts(0, &answer[32..]).ok()? else {
        return None;
    };
    let r = account
        .create_inbound_session(SessionConfig::version_1(), m.identity_key(), &m)
        .ok()?;
    let mut session = r.session;
    let opener = Opener::new(KID[0], &base_key(r.plaintext)?)?;
    let base = Zeroizing::new(random::<32>()?);
    let (kind, message) = session.encrypt(base.as_slice()).ok()?.to_parts();
    if kind != 1 {
        return None;
    }
    let mut body = sas.public_key().to_bytes().to_vec();
    body.extend_from_slice(&message);
    let code = code(sas, theirs, &peer, &own, [offer, answer, &body])?;
    Some(Secured {
        repeat: split(4, &own, &body),
        ..secured(code, Sealer::new(KID[1], base.as_slice())?, opener)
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
    let opener = Opener::new(KID[1], &base_key(session.decrypt(&m).ok()?)?)?;
    let code = code(sas, theirs, &own, &peer, [offer, answer, body])?;
    Some(secured(code, sealer, opener))
}

fn base_key(plain: Vec<u8>) -> Option<Zeroizing<Vec<u8>>> {
    let k = Zeroizing::new(plain);
    (k.len() == 32).then_some(k)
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
            E2e::Active { code } => code,
            s => panic!("nicht verschlüsselt: {s:?}"),
        }
    }

    fn pair() -> (Secure, Secure) {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        a.request(false);
        for _ in 0..60 {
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

    /// Nur eine Seite fragt; beide haben danach denselben Code. Beide Rollen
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

    /// Gewöhnliches Telefon: kein Rauschen, danach klares Ergebnis.
    #[test]
    fn gegenseite_kann_es_nicht() {
        for required in [false, true] {
            let mut a = Secure::new();
            a.request(required);
            let v = voice();
            for _ in 0..=GIVE_UP {
                match a.send(C, &v, true) {
                    Outgoing::Clear => assert!(!required, "Mikrofon trotz Pflicht"),
                    Outgoing::Silence => {}
                    Outgoing::Packet(p) => {
                        assert!(C.decode(&p).iter().all(|s| s.abs() <= 8), "hörbar");
                    }
                }
                assert_eq!(a.receive(C, &v), Received::Clear);
            }
            assert_eq!(a.state(), E2e::Failed { waiting: required });
            let after = a.send(C, &v, true);
            assert_eq!(after == Outgoing::Silence, required);
            a.release();
            assert_eq!(a.state(), E2e::Off);
            assert_eq!(a.send(C, &v, true), Outgoing::Clear);
        }
    }

    /// Echotest: Die eigene Kennung ist keine Gegenseite.
    #[test]
    fn eigenes_echo() {
        let mut a = Secure::new();
        a.request(false);
        for _ in 0..=GIVE_UP {
            if let Outgoing::Packet(p) = a.send(C, &voice(), true) {
                a.receive(C, &p);
            }
        }
        assert_eq!(a.state(), E2e::Failed { waiting: false });
    }

    /// Umgewandelter Ton (A-law → µ-law → A-law): Die leise Kennung übersteht
    /// das, der Austausch nicht. Das Ergebnis ist klar, und Reste des
    /// Austauschs sind nicht zu hören.
    #[test]
    fn server_wandelt_um() {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        a.request(false);
        let u = Codec::Pcmu;
        for _ in 0..2 * GIVE_UP {
            step(&mut a, &mut b, |_, p| {
                Some(C.encode(&u.decode(&u.encode(&C.decode(&p)))))
            });
        }
        assert_eq!(a.state(), E2e::Failed { waiting: false });
        assert_eq!(b.state(), E2e::Failed { waiting: false });
    }

    /// Ein Server, der mit beiden Seiten eigene Schlüssel aushandelt, fällt
    /// durch verschiedene Codes auf.
    #[test]
    fn server_schaltet_sich_dazwischen() {
        let (mut a, mut b) = (Secure::new(), Secure::new());
        let (mut to_a, mut to_b) = (Secure::new(), Secure::new());
        a.request(false);
        to_b.request(false);
        for _ in 0..60 {
            step(&mut a, &mut to_a, |_, p| Some(p));
            step(&mut to_b, &mut b, |_, p| Some(p));
        }
        assert_ne!(code_of(&a), code_of(&b));
    }

    /// Jedes veränderte Byte im Austausch verhindert die Verschlüsselung
    /// oder führt zu verschiedenen Codes.
    #[test]
    fn veraenderter_austausch() {
        for kind in 2..=4u8 {
            for at in [0, 31, 32, 63, 64, 95, 120] {
                let (mut a, mut b) = (Secure::new(), Secure::new());
                a.request(false);
                for _ in 0..60 {
                    step(&mut a, &mut b, |_, mut p| {
                        if p.starts_with(&MAGIC) && p[8] == kind && p[17] == 0 {
                            p[HEAD + at] ^= 1;
                        }
                        Some(p)
                    });
                }
                if let (E2e::Active { code: x }, E2e::Active { code: y }) = (a.state(), b.state()) {
                    // Gleich nur bei Füllbytes hinter der Nachricht.
                    assert_eq!(x == y, kind == 2 && at >= 96, "{kind}/{at}");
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

    /// Beliebige Pakete führen nie zu Absturz oder Verschlüsselung.
    #[test]
    fn beliebige_eingaben() {
        let mut n = 1u32;
        let mut next = || {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (n >> 16) as u8
        };
        for round in 0..300 {
            let mut s = Secure::new();
            s.request(false);
            // Kennungen beider Ordnungen: beide Rollen.
            let peer = if round % 2 == 0 { [0; 8] } else { [0xff; 8] };
            s.receive(C, &hello(C, &peer));
            for _ in 0..20 {
                let len = usize::from(next()) * 2;
                let mut p: Vec<u8> = (0..len).map(|_| next()).collect();
                if p.len() > HEAD && next() % 4 != 0 {
                    p[..8].copy_from_slice(&MAGIC);
                    p[8] = 2 + next() % 3;
                    p[9..17].copy_from_slice(&peer);
                    p[17] = 0;
                    p[18] = 1;
                }
                s.receive(C, &p);
                s.send(C, &voice(), true);
            }
            assert!(!matches!(s.state(), E2e::Active { .. }));
        }
    }
}
