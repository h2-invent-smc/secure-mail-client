//! Tonübertragung eines Gesprächs: RTP über einen eigenen UDP-Anschluss.
//!
//! Angenommen wird nur Ton von der Adresse aus der SIP-Vereinbarung. Der
//! Port darf abweichen (NAT); gesendet wird dann an den beobachteten Port.
//! Bis das Gespräch steht (`live`) und bei Stummschaltung geht nur Stille
//! hinaus, nie das Mikrofon.
//!
//! Ende-zu-Ende-Verschlüsselung (`e2e`) liegt innerhalb davon: Sie schützt
//! den Inhalt der Tonpakete, SRTP zusätzlich den Weg bis zum Anbieter.
//! Tastentöne sind für die Anlage bestimmt und nur mit SRTP geschützt;
//! solange kein lesbarer Ton hinausgehen darf, werden sie verworfen.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};

use crate::audio::CallAudio;
use crate::codec::FRAME;
use crate::e2e::{E2e, Outgoing, Received, Secure};
use crate::rtp;
use crate::sdp::Remote;
use crate::srtp::{Key, Protect, Unprotect};

const TICK: Duration = Duration::from_millis(20);
/// Vorrat im Lautsprecherpuffer, den die Wiedergabe hält (40 ms).
const SPEAKER_TARGET: usize = 2 * FRAME;
/// Ohne Ton vom Gegenüber (nicht gehalten) gilt das Gespräch als
/// abgerissen; sonst liefe es nach einem Netzausfall unbemerkt weiter.
const SILENCE_LIMIT: Duration = Duration::from_secs(60);
/// Länge eines Tastentons in Takten und Pause danach.
const DTMF_TICKS: u16 = 8;
const DTMF_GAP: u16 = 4;

/// Von außen änderbarer Zustand der Übertragung.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub remote: Remote,
    /// Gespräch steht: Mikrofon senden.
    pub live: bool,
    pub muted: bool,
}

type Change = Box<dyn FnOnce(&mut Secure) + Send>;

enum Cmd {
    Key(char),
    /// Eingriff in die Ende-zu-Ende-Verschlüsselung.
    Secure(Change),
}

/// Laufende Übertragung; endet beim Verwerfen.
pub struct Media {
    control: watch::Sender<Control>,
    cmds: mpsc::UnboundedSender<Cmd>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Media {
    /// Mit `key` ist der Ton in beide Richtungen verschlüsselt (SRTP);
    /// unverschlüsselte Pakete werden dann weder gesendet noch angenommen.
    /// `e2e`: Ausgangslage der Ende-zu-Ende-Verschlüsselung; `changed` meldet
    /// ihren Stand. `lost` wird gerufen, wenn das Gegenüber
    /// dauerhaft verstummt.
    pub fn start(
        socket: Arc<UdpSocket>,
        control: Control,
        key: Option<Key>,
        e2e: Secure,
        audio: CallAudio,
        changed: impl Fn(E2e) + Send + Sync + 'static,
        lost: impl FnOnce() + Send + 'static,
    ) -> Media {
        let (ctl, ctl_rx) = watch::channel(control);
        let (cmds, cmds_rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            run(
                &socket,
                ctl_rx,
                cmds_rx,
                key,
                e2e,
                &audio,
                &changed,
                SILENCE_LIMIT,
            )
            .await;
            lost();
        });
        Media {
            control: ctl,
            cmds,
            task,
        }
    }

    /// Ändert die Ende-zu-Ende-Verschlüsselung.
    pub fn secure(&self, f: impl FnOnce(&mut Secure) + Send + 'static) {
        let _ = self.cmds.send(Cmd::Secure(Box::new(f)));
    }

    pub fn update(&self, f: impl FnOnce(&mut Control)) {
        self.control.send_modify(f);
    }

    /// Taste senden; `false`: nicht möglich (Gegenüber ohne Tonwahl).
    pub fn key(&self, key: char) -> bool {
        self.control.borrow().remote.dtmf.is_some() && self.cmds.send(Cmd::Key(key)).is_ok()
    }
}

struct Tone {
    event: u8,
    start: u32,
    tick: u16,
}

/// RTP-Absender im Ausgleichspuffer für Ende-zu-Ende-Ton: Dort zählt die
/// geschützte Nummer aus SFrame, nicht die des Servers.
const SEALED: u32 = 0;

#[allow(clippy::too_many_arguments)]
async fn run(
    socket: &UdpSocket,
    mut control: watch::Receiver<Control>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    key: Option<Key>,
    mut e2e: Secure,
    audio: &CallAudio,
    changed: &(dyn Fn(E2e) + Send + Sync),
    silence_limit: Duration,
) {
    let mut sender = rtp::Sender::new();
    let secure = key.is_some();
    let mut protect = key.as_ref().and_then(Protect::new);
    let mut jitter = rtp::Jitter::default();
    let mut buf = [0u8; 2048];
    let mut ctl = *control.borrow_and_update();
    let mut unprotect = ctl.remote.crypto.map(|c| Unprotect::new(c.key));
    let mut target: SocketAddr = ctl.remote.addr;
    let mut heard = Instant::now();
    let mut first = true;
    let mut queue: VecDeque<char> = VecDeque::new();
    let mut tone: Option<Tone> = None;
    let mut tick = tokio::time::interval(TICK);
    let mut state = E2e::Off;
    let mut sealed = false;
    loop {
        let now = e2e.state();
        if now != state {
            // Abgebrochen: auch Gepuffertes nicht mehr abspielen.
            if now == E2e::Mismatch {
                jitter = rtp::Jitter::default();
                audio.speaker.clear();
            }
            state = now.clone();
            changed(now);
        }
        tokio::select! {
            _ = tick.tick() => {}
            r = socket.recv_from(&mut buf) => {
                // Fehler (z. B. ICMP „nicht erreichbar“): weiter im Takt.
                if let Ok((n, from)) = r
                    && from.ip().to_canonical() == ctl.remote.addr.ip().to_canonical()
                    && let Some(data) = open(secure, &mut unprotect, &buf[..n])
                    && let Some(p) = rtp::parse(&data)
                    && p.payload_type == ctl.remote.codec.payload_type()
                {
                    let codec = ctl.remote.codec;
                    let known = match e2e.receive(codec, p.payload) {
                        Received::Clear => {
                            jitter.push(p.seq, p.ssrc, codec.decode(p.payload));
                            true
                        }
                        Received::Sealed(n, load) => {
                            // Lesbar Gepuffertes darf sich nicht unter den
                            // geschützten Ton mischen.
                            if !std::mem::replace(&mut sealed, true) {
                                jitter = rtp::Jitter::default();
                                audio.speaker.clear();
                            }
                            jitter.push(n as u16, SEALED, codec.decode(&load));
                            true
                        }
                        Received::Control => true,
                        Received::Drop => false,
                    };
                    target = from;
                    if known {
                        heard = Instant::now();
                    }
                }
                continue;
            }
            Some(c) = cmds.recv() => {
                match c {
                    Cmd::Key(k) if queue.len() < 32 => queue.push_back(k),
                    Cmd::Key(_) => {}
                    Cmd::Secure(f) => f(&mut e2e),
                }
                continue;
            }
            r = control.changed() => {
                if r.is_err() {
                    return;
                }
                let new = *control.borrow_and_update();
                if new.remote.addr != ctl.remote.addr {
                    target = new.remote.addr;
                }
                if new.remote.sends != ctl.remote.sends || new.live != ctl.live {
                    heard = Instant::now();
                }
                // Neuer Schlüssel: neuer Zustand. Beim alten bleibt er, sonst
                // ließen sich Pakete wiederholen.
                if new.remote.crypto.map(|c| c.key) != unprotect.as_ref().map(|u| *u.key()) {
                    unprotect = new.remote.crypto.map(|c| Unprotect::new(c.key));
                }
                ctl = new;
                continue;
            }
        }

        // Wiedergabe.
        while audio.speaker.len() < SPEAKER_TARGET {
            match jitter.pop() {
                Some(pcm) => audio.speaker.push(&pcm),
                None => break,
            }
        }

        // Aufnahme immer abholen, auch wenn nichts gesendet wird.
        let mic = audio.mic.take(FRAME);
        // Tastentöne sind für den Server lesbar.
        if e2e.held() {
            queue.clear();
            tone = None;
        }
        if ctl.live
            && ctl.remote.receives
            && tone.is_none()
            && let Some(event) = queue.pop_front().and_then(rtp::dtmf_event)
        {
            tone = Some(Tone {
                event,
                start: sender.timestamp(),
                tick: 0,
            });
        }
        if ctl.remote.receives {
            let dtmf = ctl.remote.dtmf;
            let mut packets: Vec<Vec<u8>> = Vec::new();
            match (&mut tone, dtmf) {
                (Some(t), Some(pt)) if t.tick < DTMF_TICKS => {
                    t.tick += 1;
                    let end = t.tick == DTMF_TICKS;
                    let load = rtp::dtmf_payload(t.event, end, t.tick * FRAME as u16);
                    // Das Ende dreifach (RFC 4733 Abschn. 2.5.1.4).
                    for _ in 0..if end { 3 } else { 1 } {
                        packets.push(sender.packet(pt, t.tick == 1, t.start, &load));
                    }
                }
                _ => {
                    if let Some(t) = &mut tone {
                        t.tick += 1;
                        if t.tick >= DTMF_TICKS + DTMF_GAP {
                            tone = None;
                        }
                    }
                    let pcm = if ctl.live && !ctl.muted {
                        mic
                    } else {
                        vec![0; FRAME]
                    };
                    let codec = ctl.remote.codec;
                    let clear = codec.encode(&pcm);
                    // Vor der Annahme ruht der Austausch: Die Gegenseite
                    // hört noch nicht zu.
                    let load = if ctl.live {
                        match e2e.send(codec, &clear, ctl.remote.sends) {
                            Outgoing::Clear => clear,
                            Outgoing::Silence => codec.encode(&[0; FRAME]),
                            Outgoing::Packet(p) => p,
                        }
                    } else {
                        clear
                    };
                    let ts = sender.timestamp();
                    packets.push(sender.packet(codec.payload_type(), first, ts, &load));
                    first = false;
                }
            }
            for p in packets {
                let p = match (&mut protect, secure) {
                    (Some(s), _) => s.packet(&p),
                    (None, false) => Some(p),
                    (None, true) => None,
                };
                let Some(p) = p else { continue };
                let _ = socket.send_to(&p, target).await;
            }
        }
        sender.advance(FRAME as u32);
        if ctl.live && ctl.remote.sends && heard.elapsed() > silence_limit {
            return;
        }
    }
}

/// Klartext eines empfangenen Pakets; `None`: verwerfen.
fn open<'a>(secure: bool, u: &mut Option<Unprotect>, data: &'a [u8]) -> Option<Cow<'a, [u8]>> {
    match u {
        Some(u) if secure => u.packet(data).map(Cow::Owned),
        None if !secure => Some(Cow::Borrowed(data)),
        _ => None,
    }
}

/// Puffer zwischen Tonhardware und Übertragung (8 kHz, ein Kanal). Voll:
/// Ältestes fällt weg, damit die Verzögerung begrenzt bleibt.
#[derive(Clone)]
pub struct Queue(Arc<(Mutex<VecDeque<i16>>, usize)>);

impl Queue {
    pub fn new(limit: usize) -> Queue {
        Queue(Arc::new((
            Mutex::new(VecDeque::with_capacity(limit)),
            limit,
        )))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<i16>> {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn push(&self, pcm: &[i16]) {
        let mut q = self.lock();
        q.extend(pcm);
        let over = q.len().saturating_sub(self.0.1);
        q.drain(..over);
    }

    /// `n` Werte; fehlende sind Stille.
    pub fn take(&self, n: usize) -> Vec<i16> {
        let mut q = self.lock();
        let have = q.len().min(n);
        let mut v: Vec<i16> = q.drain(..have).collect();
        v.resize(n, 0);
        v
    }

    pub fn pop(&self) -> i16 {
        self.lock().pop_front().unwrap_or(0)
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Codec;
    use crate::srtp::Crypto;

    fn remote(addr: SocketAddr) -> Remote {
        Remote {
            addr,
            codec: Codec::Pcma,
            dtmf: Some(101),
            sends: true,
            receives: true,
            crypto: None,
        }
    }

    fn audio() -> CallAudio {
        CallAudio {
            mic: Queue::new(80_000),
            speaker: Queue::new(80_000),
        }
    }

    async fn pair() -> (Arc<UdpSocket>, UdpSocket) {
        (
            Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()),
            UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        )
    }

    async fn recv(s: &UdpSocket) -> (u8, Vec<u8>) {
        let mut b = [0u8; 2048];
        let n = tokio::time::timeout(Duration::from_secs(3), s.recv(&mut b))
            .await
            .expect("kein Paket")
            .unwrap();
        let p = rtp::parse(&b[..n]).unwrap();
        (p.payload_type, p.payload.to_vec())
    }

    fn quiet(p: &[u8]) -> bool {
        Codec::Pcma.decode(p).iter().all(|s| s.abs() < 100)
    }

    /// Vor der Annahme und stummgeschaltet verlässt nie Mikrofonton das Gerät.
    #[tokio::test]
    async fn mikrofon_nur_im_gespraech() {
        let (own, peer) = pair().await;
        let a = audio();
        a.mic.push(&vec![8_000; 80_000]);
        let ctl = Control {
            remote: remote(peer.local_addr().unwrap()),
            live: false,
            muted: false,
        };
        let m = Media::start(own, ctl, None, Secure::new(), a, |_| {}, || {});
        for _ in 0..5 {
            assert!(quiet(&recv(&peer).await.1));
        }
        m.update(|c| c.live = true);
        let mut loud = false;
        for _ in 0..10 {
            loud |= !quiet(&recv(&peer).await.1);
        }
        assert!(loud);
        m.update(|c| c.muted = true);
        // Schon verschickte Pakete abwarten.
        for _ in 0..4 {
            recv(&peer).await;
        }
        for _ in 0..5 {
            assert!(quiet(&recv(&peer).await.1));
        }
    }

    #[tokio::test]
    async fn ton_nur_vom_vereinbarten_gegenueber() {
        let (own, peer) = pair().await;
        let to = own.local_addr().unwrap();
        let a = audio();
        // Vereinbart ist eine andere Adresse als die des Absenders.
        let ctl = Control {
            remote: remote("127.0.0.2:4000".parse().unwrap()),
            live: true,
            muted: false,
        };
        let m = Media::start(
            Arc::clone(&own),
            ctl,
            None,
            Secure::new(),
            a.clone(),
            |_| {},
            || {},
        );
        let mut s = rtp::Sender::new();
        let load = Codec::Pcma.encode(&[8_000; FRAME]);
        for _ in 0..10 {
            peer.send_to(&s.packet(8, false, 0, &load), to)
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(a.speaker.is_empty(), "fremder Ton wiedergegeben");
        m.update(|c| c.remote = remote(peer.local_addr().unwrap()));
        tokio::time::sleep(Duration::from_millis(40)).await;
        for _ in 0..10 {
            peer.send_to(&s.packet(8, false, 0, &load), to)
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(a.speaker.take(FRAME).iter().any(|s| *s > 7_000));
    }

    #[tokio::test]
    async fn tasten_und_abriss() {
        let (own, peer) = pair().await;
        let ctl = Control {
            remote: remote(peer.local_addr().unwrap()),
            live: true,
            muted: false,
        };
        let m = Media::start(own, ctl, None, Secure::new(), audio(), |_| {}, || {});
        assert!(m.key('5'));
        let mut ends = 0;
        for _ in 0..30 {
            let (pt, p) = recv(&peer).await;
            if pt == 101 {
                assert_eq!(p[0], 5);
                ends += u32::from(p[1] & 0x80 != 0);
            }
        }
        assert_eq!(ends, 3);
        m.update(|c| c.remote.dtmf = None);
        assert!(!m.key('5'));

        // Verstummt das Gegenüber, endet die Übertragung.
        let (own, peer) = pair().await;
        let (_c, c_rx) = watch::channel(Control {
            remote: remote(peer.local_addr().unwrap()),
            live: true,
            muted: false,
        });
        let (_k, k_rx) = mpsc::unbounded_channel();
        let a = audio();
        let r = run(
            &own,
            c_rx,
            k_rx,
            None,
            Secure::new(),
            &a,
            &|_| {},
            Duration::from_millis(200),
        );
        tokio::time::timeout(Duration::from_secs(3), r)
            .await
            .expect("Abriss nicht erkannt");
    }

    /// Mit Schlüssel geht nie ein lesbares Paket hinaus, und nur echte
    /// Pakete des Gegenübers werden wiedergegeben.
    #[tokio::test]
    async fn verschluesselter_ton() {
        let (own, peer) = pair().await;
        let to = own.local_addr().unwrap();
        let (mine, theirs) = (Key::random().unwrap(), Key::random().unwrap());
        let a = audio();
        a.mic.push(&vec![8_000; 80_000]);
        let mut r = remote(peer.local_addr().unwrap());
        r.crypto = Some(Crypto {
            tag: 1,
            key: theirs,
        });
        let ctl = Control {
            remote: r,
            live: true,
            muted: false,
        };
        let m = Media::start(
            own,
            ctl,
            Some(mine),
            Secure::new(),
            a.clone(),
            |_| {},
            || {},
        );
        let mut rx = Unprotect::new(mine);
        let mut b = [0u8; 2048];
        for _ in 0..5 {
            let n = peer.recv(&mut b).await.unwrap();
            let clear = rx.packet(&b[..n]).expect("nicht verschlüsselt");
            let p = rtp::parse(&clear).unwrap();
            assert!(!quiet(p.payload));
        }
        let mut s = rtp::Sender::new();
        let load = Codec::Pcma.encode(&[8_000; FRAME]);
        let mut tx = Protect::new(&theirs).unwrap();
        // Unverschlüsselt und mit falschem Schlüssel: still bleiben.
        let mut wrong = Protect::new(&mine).unwrap();
        for _ in 0..10 {
            let p = s.packet(8, false, 0, &load);
            peer.send_to(&p, to).await.unwrap();
            peer.send_to(&wrong.packet(&p).unwrap(), to).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(a.speaker.is_empty(), "unechter Ton wiedergegeben");
        for _ in 0..10 {
            let p = tx.packet(&s.packet(8, false, 0, &load)).unwrap();
            peer.send_to(&p, to).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(a.speaker.take(FRAME).iter().any(|s| *s > 7_000));
        // Fällt der Schlüssel des Gegenübers weg, wird nichts mehr gehört.
        m.update(|c| c.remote.crypto = None);
        // Vorrat des Puffers abspielen.
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            a.speaker.take(80_000);
        }
        for _ in 0..10 {
            peer.send_to(&s.packet(8, false, 0, &load), to)
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(a.speaker.take(FRAME).iter().all(|s| *s < 7_000));
    }

    /// Zwei Übertragungen, je über einen Server verbunden, der die Köpfe der
    /// Pakete neu schreibt.
    #[tokio::test]
    async fn ende_zu_ende() {
        let (sa, pa) = pair().await;
        let (sb, pb) = pair().await;
        let (to_a, to_b) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
        let ctl = |p: &UdpSocket| Control {
            remote: remote(p.local_addr().unwrap()),
            live: true,
            muted: false,
        };
        let (aa, ab) = (audio(), audio());
        aa.mic.push(&vec![8_000; 80_000]);
        let (ta, mut ra) = watch::channel(E2e::Off);
        let (tb, mut rb) = watch::channel(E2e::Off);
        let (ca, cb) = (ctl(&pa), ctl(&pb));
        let a = Media::start(
            sa,
            ca,
            None,
            Secure::new(),
            aa.clone(),
            move |s| drop(ta.send(s)),
            || {},
        );
        let b = Media::start(
            sb,
            cb,
            None,
            Secure::new(),
            ab.clone(),
            move |s| drop(tb.send(s)),
            || {},
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let tones = Arc::new(Mutex::new(Vec::new()));
        let keys = Arc::clone(&tones);
        let relay = tokio::spawn(async move {
            let (mut x, mut y) = ([0u8; 2048], [0u8; 2048]);
            let (mut out_a, mut out_b) = (rtp::Sender::new(), rtp::Sender::new());
            loop {
                tokio::select! {
                    Ok(n) = pa.recv(&mut x) => {
                        let p = rtp::parse(&x[..n]).unwrap();
                        if p.payload_type == 101 {
                            keys.lock().unwrap().push(p.payload[0]);
                            continue;
                        }
                        let load = p.payload.to_vec();
                        let p = out_b.packet(8, false, 0, &load);
                        log.lock().unwrap().push(load);
                        pb.send_to(&p, to_b).await.unwrap();
                    }
                    Ok(n) = pb.recv(&mut y) => {
                        let load = rtp::parse(&y[..n]).unwrap().payload.to_vec();
                        let p = out_a.packet(8, false, 0, &load);
                        pa.send_to(&p, to_a).await.unwrap();
                    }
                }
            }
        });
        // Ohne Anfrage ein gewöhnliches Gespräch.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(seen.lock().unwrap().iter().any(|p| !quiet(p)));
        assert_eq!(*ra.borrow(), E2e::Off);
        assert!(a.key('1'));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(tones.lock().unwrap().contains(&1));
        // Eine Anfrage allein ändert für die Gegenseite nichts.
        a.secure(|s| s.request(false));
        let limit = Duration::from_secs(5);
        let asked = rb.wait_for(|s| *s == E2e::Asked);
        tokio::time::timeout(limit, asked).await.unwrap().unwrap();
        b.secure(|s| s.request(false));
        let active = |s: &E2e| matches!(s, E2e::Active { .. });
        let x = tokio::time::timeout(limit, ra.wait_for(active)).await;
        let x = x.expect("nicht verschlüsselt").unwrap().clone();
        let y = tokio::time::timeout(limit, rb.wait_for(active)).await;
        assert_eq!(x, *y.expect("nicht verschlüsselt").unwrap());
        // Server sieht keinen Ton mehr, die Gegenseite hört ihn.
        seen.lock().unwrap().clear();
        ab.speaker.take(80_000);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let clear = Codec::Pcma.encode(&[8_000; FRAME]);
        {
            let seen = seen.lock().unwrap();
            assert!(seen.len() > 5);
            assert!(seen.iter().all(|p| p.windows(4).all(|w| w != &clear[..4])));
        }
        assert!(ab.speaker.take(FRAME).iter().any(|s| *s > 7_000));
        // Tastentöne könnte der Server lesen: Es gehen keine hinaus.
        tones.lock().unwrap().clear();
        for k in ['1', '2', '3', '4'] {
            a.key(k);
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(tones.lock().unwrap().is_empty(), "Tastenton gesendet");
        // Halten und Fortsetzen (re-INVITE): kein neuer Austausch, derselbe
        // Code, nie lesbarer Ton.
        for on in [false, true] {
            a.update(|c| (c.remote.sends, c.remote.receives) = (on, on));
            b.update(|c| (c.remote.sends, c.remote.receives) = (on, on));
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(*ra.borrow(), x);
        }
        aa.mic.take(80_000);
        ab.speaker.take(80_000);
        aa.mic.push(&vec![8_000; 80_000]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(ab.speaker.take(80_000).iter().any(|s| *s > 7_000));
        {
            let seen = seen.lock().unwrap();
            assert!(seen.iter().all(|p| p.windows(4).all(|w| w != &clear[..4])));
        }
        // Gemeldete Abweichung: nur noch Stille.
        let E2e::Active { code, .. } = x else {
            panic!()
        };
        a.secure(move |s| s.compared(&code, false));
        let gone = ra.wait_for(|s| *s == E2e::Mismatch);
        tokio::time::timeout(limit, gone).await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        seen.lock().unwrap().clear();
        aa.mic.push(&vec![8_000; 80_000]);
        a.key('5');
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(seen.lock().unwrap().iter().all(|p| quiet(p)));
        assert!(tones.lock().unwrap().is_empty());
        relay.abort();
    }

    /// Weder lesbar noch nach einem abweichenden Code bleibt Ton im Puffer:
    /// Der Server schiebt vor dem Umschalten einen Vorrat unter, passend
    /// nummeriert zum geschützten Ton.
    #[tokio::test]
    async fn puffer_beim_umschalten_leer() {
        let (own, server) = pair().await;
        let to = own.local_addr().unwrap();
        let a = audio();
        let ctl = Control {
            remote: remote(server.local_addr().unwrap()),
            live: true,
            muted: false,
        };
        let (tx, mut state) = watch::channel(E2e::Off);
        let note = move |s| drop(tx.send(s));
        let m = Media::start(own, ctl, None, Secure::new(), a.clone(), note, || {});
        let codec = Codec::Pcma;
        let (loud, quiet) = (codec.encode(&[8_000; FRAME]), codec.encode(&[0; FRAME]));
        let mut out = rtp::Sender::new();
        // Absender 0 ist der Platz des geschützten Tons.
        let mut packet = move |seq: Option<u16>, load: &[u8]| {
            let mut p = out.packet(8, false, 0, load);
            if let Some(n) = seq {
                p[2..4].copy_from_slice(&n.to_be_bytes());
                p[8..12].copy_from_slice(&SEALED.to_be_bytes());
            }
            p
        };
        let heard = |a: &CallAudio| a.speaker.take(80_000).iter().any(|s| s.abs() > 7_000);
        let mut peer = Secure::new();
        peer.request(true);
        m.secure(|s| s.request(true));
        let mut filled = false;
        let mut b = [0u8; 2048];
        while !matches!(*state.borrow_and_update(), E2e::Active { .. }) {
            let n = tokio::time::timeout(Duration::from_secs(5), server.recv(&mut b));
            let n = n.await.expect("kein Austausch").unwrap();
            peer.receive(codec, rtp::parse(&b[..n]).unwrap().payload);
            if !std::mem::replace(&mut filled, true) {
                for n in 3..15 {
                    let p = packet(Some(n), &loud);
                    server.send_to(&p, to).await.unwrap();
                }
            }
            // Schneller als der Vorrat abläuft.
            for _ in 0..10 {
                if let Outgoing::Packet(load) = peer.send(codec, &quiet, true) {
                    let p = packet(None, &load);
                    server.send_to(&p, to).await.unwrap();
                }
                // Danach wie gewöhnlich ein Paket je Takt: Ein Schwall
                // verdrängte den Vorrat von selbst.
                if matches!(peer.state(), E2e::Active { .. }) {
                    break;
                }
            }
        }
        // Was bis hierher ankam, war vor dem Umschalten.
        a.speaker.take(80_000);
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(!heard(&a), "lesbarer Ton nach dem Umschalten");
        }

        // Vorrat an echtem Ton, dann meldet der Nutzer eine Abweichung.
        for _ in 0..12 {
            let Outgoing::Packet(load) = peer.send(codec, &loud, true) else {
                panic!()
            };
            let p = packet(None, &load);
            server.send_to(&p, to).await.unwrap();
        }
        while !heard(&a) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let E2e::Active { code, .. } = state.borrow().clone() else {
            panic!()
        };
        m.secure(move |s| s.compared(&code, false));
        let gone = state.wait_for(|s| *s == E2e::Mismatch);
        tokio::time::timeout(Duration::from_secs(5), gone)
            .await
            .unwrap()
            .unwrap();
        for _ in 0..10 {
            assert!(!heard(&a), "Ton nach der Abweichung");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
