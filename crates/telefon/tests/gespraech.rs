//! Gespräche gegen einen nachgebildeten SIP-Server (nur Loopback).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rsipstack::dialog::authenticate::compute_digest;
use rsipstack::sip::Method;
use rsipstack::sip::headers::auth::Algorithm;
use telefon::audio::{Audio, CallAudio, Tone};
use telefon::codec::Codec;
use telefon::e2e::{E2e, Rule};
use telefon::media::Queue;
use telefon::rtp;
use telefon::srtp::{Crypto, Key, Protect, Unprotect};
use telefon::{
    Account, CallRecord, Observer, Outcome, Phase, Phone, Registration, Snapshot, Transport,
};
use testserver::TestCa;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::watch;
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(5);

// ---------------------------------------------------- Nachgebildeter Server

#[derive(Debug, Clone)]
struct Msg {
    start: String,
    headers: Vec<(String, String)>,
    body: String,
    from: SocketAddr,
}

impl Msg {
    fn parse(data: &[u8], from: SocketAddr) -> Option<Msg> {
        let text = std::str::from_utf8(data).ok()?;
        let (head, body) = text.split_once("\r\n\r\n")?;
        let mut lines = head.split("\r\n");
        let start = lines.next()?.to_owned();
        if start.is_empty() {
            return None;
        }
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        Some(Msg {
            start,
            headers,
            body: body.to_owned(),
            from,
        })
    }

    fn get(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map_or("", |(_, v)| v)
    }

    fn is(&self, method: &str) -> bool {
        self.start.starts_with(&format!("{method} "))
    }

    fn status(&self) -> u16 {
        self.start
            .strip_prefix("SIP/2.0 ")
            .and_then(|s| s.get(..3))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    }
}

struct Server {
    sock: UdpSocket,
    password: String,
    /// Anfragen nach der Anmeldung, die noch niemand abgeholt hat.
    registers: u32,
    logouts: u32,
    /// Beantwortet Anmeldungen mit 503.
    down: bool,
    client: Option<SocketAddr>,
}

fn random() -> String {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest_params(v: &str) -> HashMap<String, String> {
    v.trim_start_matches("Digest ")
        .split(',')
        .filter_map(|p| p.trim().split_once('='))
        .map(|(k, v)| (k.to_owned(), v.trim_matches('"').to_owned()))
        .collect()
}

impl Server {
    async fn new() -> Server {
        Server {
            sock: UdpSocket::bind("127.0.0.1:0").await.unwrap(),
            password: random(),
            registers: 0,
            logouts: 0,
            down: false,
            client: None,
        }
    }

    fn account(&self) -> Account {
        Account {
            server: "127.0.0.1".into(),
            port: self.sock.local_addr().unwrap().port(),
            transport: Transport::Udp,
            srtp: false,
            domain: Some("example.org".into()),
            username: "alice".into(),
            auth_username: None,
            password: Zeroizing::new(self.password.clone()),
            display_name: None,
        }
    }

    async fn respond(&self, m: &Msg, status: &str, tag: &str, extra: &str, body: &str) {
        let mut s = format!("SIP/2.0 {status}\r\n");
        for (k, v) in &m.headers {
            match k.as_str() {
                "via" => s += &format!("Via: {v};received=127.0.0.1\r\n"),
                "from" => s += &format!("From: {v}\r\n"),
                "to" if v.contains("tag=") || tag.is_empty() => s += &format!("To: {v}\r\n"),
                "to" => s += &format!("To: {v};tag={tag}\r\n"),
                "call-id" => s += &format!("Call-ID: {v}\r\n"),
                "cseq" => s += &format!("CSeq: {v}\r\n"),
                _ => {}
            }
        }
        s += extra;
        if !body.is_empty() {
            s += "Content-Type: application/sdp\r\n";
        }
        s += &format!("Content-Length: {}\r\n\r\n{body}", body.len());
        self.sock.send_to(s.as_bytes(), m.from).await.unwrap();
    }

    /// Prüft die Digest-Antwort; fordert sie sonst an.
    async fn authorized(&self, m: &Msg, method: Method) -> bool {
        let header = m.get("authorization");
        if !header.is_empty() {
            assert!(!header.contains(&self.password), "Passwort im Klartext");
            let p = digest_params(header);
            let expected = compute_digest(
                &p["username"],
                &self.password,
                &p["realm"],
                &p["nonce"],
                &method,
                &p["uri"],
                Algorithm::Md5,
                None,
            );
            if p["username"] == "alice" && expected == p["response"] {
                return true;
            }
        }
        // Ohne `algorithm` gilt MD5 (RFC 3261); beides kommt vor.
        let algorithm = if method == Method::Register {
            ", algorithm=MD5"
        } else {
            ""
        };
        let extra = format!(
            "WWW-Authenticate: Digest realm=\"example.org\", nonce=\"{}\"{algorithm}\r\n",
            random()
        );
        self.respond(m, "401 Unauthorized", "srv", &extra, "").await;
        false
    }

    /// Nächste Nachricht außer Anmeldungen und Lebenszeichen.
    async fn next(&mut self) -> Msg {
        let mut buf = vec![0u8; 65_536];
        loop {
            let (n, from) = tokio::time::timeout(WAIT, self.sock.recv_from(&mut buf))
                .await
                .expect("keine Nachricht vom Telefon")
                .unwrap();
            let Some(m) = Msg::parse(&buf[..n], from) else {
                continue;
            };
            if !m.is("REGISTER") {
                return m;
            }
            self.registers += 1;
            if self.down {
                self.respond(&m, "503 Service Unavailable", "srv", "", "")
                    .await;
                continue;
            }
            if self.authorized(&m, Method::Register).await {
                self.client = Some(from);
                let expires = m.get("expires").to_owned();
                if expires == "0" {
                    self.logouts += 1;
                }
                let extra = format!("Contact: {};expires={expires}\r\n", m.get("contact"));
                self.respond(&m, "200 OK", "srv", &extra, "").await;
            }
        }
    }

    /// Bearbeitet Anmeldungen, bis `f` fertig ist.
    async fn during<T>(&mut self, f: impl Future<Output = T>) -> T {
        tokio::select! {
            r = f => r,
            m = self.next() => panic!("unerwartet: {}", m.start),
        }
    }

    /// Nächste Nachricht, auf die `f` zutrifft; andere werden übergangen.
    async fn until(&mut self, f: impl Fn(&Msg) -> bool) -> Msg {
        loop {
            let m = self.next().await;
            if f(&m) {
                return m;
            }
        }
    }

    fn invite(&self, call: &str, from: &str, body: &str) -> String {
        let me = self.sock.local_addr().unwrap();
        request("INVITE", me, call, "", from, 1, body)
    }

    async fn send(&self, text: &str) {
        self.sock
            .send_to(text.as_bytes(), self.client.unwrap())
            .await
            .unwrap();
    }
}

fn request(
    method: &str,
    me: SocketAddr,
    call: &str,
    to_tag: &str,
    from: &str,
    cseq: u32,
    body: &str,
) -> String {
    let content = if body.is_empty() {
        String::new()
    } else {
        "Content-Type: application/sdp\r\n".into()
    };
    // CANCEL und ACK auf Fehler gehören zur Transaktion des INVITE.
    let branch = if method == "ACK" && to_tag.starts_with('=') {
        random()
    } else {
        format!("{call}{cseq}")
    };
    let to_tag = to_tag.trim_start_matches('=');
    let to = if to_tag.is_empty() {
        String::new()
    } else {
        format!(";tag={to_tag}")
    };
    format!(
        "{method} sip:alice@example.org SIP/2.0\r\nVia: SIP/2.0/UDP {me};branch=z9hG4bK{branch}\r\n\
         Max-Forwards: 70\r\nFrom: {from};tag=peer\r\nTo: <sip:alice@example.org>{to}\r\n\
         Call-ID: {call}\r\nCSeq: {cseq} {method}\r\nContact: <sip:peer@{me}>\r\n{content}\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn tag(m: &Msg, header: &str) -> String {
    m.get(header)
        .split("tag=")
        .nth(1)
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

fn offer(at: SocketAddr, direction: &str) -> String {
    format!(
        "v=0\r\no=- 1 1 IN IP4 {ip}\r\ns=-\r\nc=IN IP4 {ip}\r\nt=0 0\r\n\
         m=audio {} RTP/AVP 8 101\r\na=rtpmap:8 PCMA/8000\r\n\
         a=rtpmap:101 telephone-event/8000\r\na={direction}\r\n",
        at.port(),
        ip = at.ip()
    )
}

fn sdp_port(body: &str) -> u16 {
    let m = body.lines().find(|l| l.starts_with("m=audio ")).unwrap();
    m.split(' ').nth(1).unwrap().parse().unwrap()
}

// ------------------------------------------------------ Telefon mit Attrappe

#[derive(Default)]
struct FakeAudio {
    broken: Mutex<bool>,
    open: Mutex<Option<CallAudio>>,
    tone: Mutex<Option<Tone>>,
}

impl Audio for FakeAudio {
    fn open(&self) -> Result<CallAudio, String> {
        if *self.broken.lock().unwrap() {
            return Err("Kein Mikrofon.".into());
        }
        let a = CallAudio {
            mic: Queue::new(80_000),
            speaker: Queue::new(80_000),
        };
        a.mic.push(&vec![8_000; 80_000]);
        *self.open.lock().unwrap() = Some(a.clone());
        Ok(a)
    }
    fn close(&self) {
        *self.open.lock().unwrap() = None;
    }
    fn tone(&self, tone: Option<Tone>) {
        *self.tone.lock().unwrap() = tone;
    }
}

#[derive(Default)]
struct Log(Mutex<Vec<CallRecord>>, Mutex<Vec<Registration>>);

impl Observer for Log {
    fn changed(&self, s: &Snapshot) {
        self.1.lock().unwrap().push(s.registration.clone());
    }
    fn ended(&self, r: &CallRecord) {
        self.0.lock().unwrap().push(r.clone());
    }
}

struct Rig {
    server: Server,
    phone: Arc<Phone>,
    audio: Arc<FakeAudio>,
    log: Arc<Log>,
}

async fn wait(phone: &Phone, f: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let r = tokio::time::timeout(WAIT, async {
        loop {
            let s = phone.snapshot();
            if f(&s) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    r.await
        .unwrap_or_else(|_| panic!("Zustand nicht erreicht: {:?}", phone.snapshot()))
}

async fn rig() -> Rig {
    let server = Server::new().await;
    let account = server.account();
    rig_with(server, account).await
}

async fn rig_with(mut server: Server, account: Account) -> Rig {
    let audio = Arc::new(FakeAudio::default());
    let log = Arc::new(Log::default());
    let sound: Arc<dyn Audio> = Arc::clone(&audio) as _;
    let phone = Arc::new(Phone::start(account, sound, Arc::clone(&log) as _));
    let s = server
        .during(wait(&phone, |s| {
            s.registration != Registration::Connecting && s.registration != Registration::Off
        }))
        .await;
    assert_eq!(s.registration, Registration::Online);
    Rig {
        server,
        phone,
        audio,
        log,
    }
}

impl Rig {
    fn last(&self) -> CallRecord {
        self.log
            .0
            .lock()
            .unwrap()
            .last()
            .expect("kein Eintrag")
            .clone()
    }

    async fn phase(&self, p: Phase) -> telefon::CallInfo {
        let s = wait(&self.phone, |s| {
            s.call.as_ref().is_some_and(|c| c.phase == p)
        });
        s.await.call.unwrap()
    }

    async fn idle(&self) {
        wait(&self.phone, |s| s.call.is_none()).await;
        assert!(self.audio.open.lock().unwrap().is_none(), "Mikrofon offen");
    }

    /// Wählt und beantwortet die Anmeldeaufforderung des Servers.
    async fn dial(&mut self, number: &str) -> Msg {
        self.dial_with(number, false).await
    }

    async fn dial_with(&mut self, number: &str, secure: bool) -> Msg {
        self.phone.dial(number, secure).await.unwrap();
        loop {
            let m = self.server.until(|m| m.is("INVITE")).await;
            if self.server.authorized(&m, Method::Invite).await {
                return m;
            }
        }
    }

    /// Eingehender, angenommener Anruf; liefert das eigene Tag und den Port.
    async fn talk(&mut self, call: &str, media: &UdpSocket) -> (String, u16) {
        self.talk_with(call, media, Some(Rule::Open)).await
    }

    /// `rule`: Vorgabe des Kontakts, während es klingelt.
    async fn talk_with(
        &mut self,
        call: &str,
        media: &UdpSocket,
        rule: Option<Rule>,
    ) -> (String, u16) {
        let body = offer(media.local_addr().unwrap(), "sendrecv");
        let inv = self
            .server
            .invite(call, "\"Erika\" <sip:+4930123456@example.org>", &body);
        self.server.send(&inv).await;
        let info = self.phase(Phase::Incoming).await;
        assert_eq!(info.number, "+4930123456");
        assert_eq!(*self.audio.tone.lock().unwrap(), Some(Tone::Ring));
        assert!(
            self.audio.open.lock().unwrap().is_none(),
            "Mikrofon beim Klingeln"
        );
        if let Some(rule) = rule {
            self.phone.rule(info.id, rule);
        }
        self.phone.answer(info.id).await.unwrap();
        let ok = self.server.until(|m| m.status() == 200).await;
        let t = tag(&ok, "to");
        let me = self.server.sock.local_addr().unwrap();
        self.server
            .send(&request("ACK", me, call, &format!("={t}"), FROM, 1, ""))
            .await;
        self.phase(Phase::Active).await;
        assert_eq!(*self.audio.tone.lock().unwrap(), None);
        (t, sdp_port(&ok.body))
    }
}

const FROM: &str = "\"Erika\" <sip:+4930123456@example.org>";

/// Pakete in beide Richtungen; das Mikrofon der Attrappe ist laut.
async fn audio_flows(rig: &Rig, media: &UdpSocket, port: u16) {
    let mut buf = [0u8; 2048];
    let loud = async {
        loop {
            let (n, _) = media.recv_from(&mut buf).await.unwrap();
            let p = rtp::parse(&buf[..n]).unwrap();
            if Codec::Pcma.decode(p.payload).iter().any(|s| *s > 7_000) {
                break;
            }
        }
    };
    tokio::time::timeout(WAIT, loud)
        .await
        .expect("kein Ton gesendet");
    let mut s = rtp::Sender::new();
    for _ in 0..12 {
        let p = s.packet(8, false, 0, &Codec::Pcma.encode(&[8_000; 160]));
        media.send_to(&p, ("127.0.0.1", port)).await.unwrap();
    }
    let speaker = rig
        .audio
        .open
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .speaker
        .clone();
    let heard = async {
        while !speaker.take(160).iter().any(|s| *s > 7_000) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(WAIT, heard)
        .await
        .expect("kein Ton gehört");
}

async fn media() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").await.unwrap()
}

// -------------------------------------------------------------------- Tests

#[tokio::test]
async fn anmelden_und_abmelden() {
    let mut r = rig().await;
    assert!(r.server.registers >= 2, "ohne Aufforderung angemeldet");
    let p = Arc::clone(&r.phone);
    r.server.during(async move { p.stop().await }).await;
    assert_eq!(r.server.logouts, 1);
    assert_eq!(r.phone.snapshot().registration, Registration::Off);
    assert!(r.phone.dial("123", false).await.is_err());
}

/// Ein falsches Passwort wird nicht wiederholt versucht (Sperre beim Anbieter).
#[tokio::test]
async fn falsches_passwort() {
    let mut server = Server::new().await;
    let mut account = server.account();
    account.password = Zeroizing::new(random());
    let phone = Phone::start(
        account,
        Arc::new(FakeAudio::default()),
        Arc::new(Log::default()),
    );
    let s = server
        .during(wait(&phone, |s| {
            matches!(s.registration, Registration::Failed { .. })
        }))
        .await;
    assert!(matches!(
        s.registration,
        Registration::Failed { rejected: true, .. }
    ));
    let before = server.registers;
    server
        .during(tokio::time::sleep(Duration::from_secs(4)))
        .await;
    assert_eq!(server.registers, before);
    assert!(
        phone.dial("123", false).await.is_err(),
        "wählen ohne Anmeldung"
    );
    phone.retry();
    server
        .during(tokio::time::sleep(Duration::from_millis(500)))
        .await;
    assert!(server.registers > before, "erneut versuchen");
}

/// Bei einem Ausfall bleibt der Status auf „Fehler“, auch während weiterer
/// Versuche; erst ein Erfolg oder der Knopf des Nutzers ändert ihn.
#[tokio::test]
async fn ausfall_bleibt_sichtbar() {
    let mut server = Server::new().await;
    server.down = true;
    let phone = Arc::new(Phone::start(
        server.account(),
        Arc::new(FakeAudio::default()),
        Arc::new(Log::default()),
    ));
    let failed = |s: &telefon::Snapshot| {
        matches!(
            s.registration,
            Registration::Failed {
                rejected: false,
                ..
            }
        )
    };
    server.during(wait(&phone, failed)).await;
    let before = server.registers;
    let p = Arc::clone(&phone);
    let watch = async move {
        for _ in 0..800 {
            assert!(failed(&p.snapshot()), "{:?}", p.snapshot());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    server.during(watch).await;
    assert!(server.registers > before, "kein neuer Versuch");

    server.down = false;
    phone.retry();
    let s = wait(&phone, |s| s.registration == Registration::Online);
    server.during(s).await;
}

#[tokio::test]
async fn anrufen_sprechen_auflegen() {
    let mut r = rig().await;
    let m = media().await;
    let inv = r.dial("+4930999").await;
    assert!(
        inv.start.contains("sip:+4930999@example.org"),
        "{}",
        inv.start
    );
    assert!(r.phone.dial("1", false).await.is_err(), "zweites Gespräch");
    r.server.respond(&inv, "180 Ringing", "peer", "", "").await;
    r.phase(Phase::Ringing).await;
    assert_eq!(*r.audio.tone.lock().unwrap(), Some(Tone::Ringback));
    // Ein Contact mit fremder Adresse lenkt nichts um.
    let extra = "Contact: <sip:x@127.0.0.9:9>\r\n";
    let body = offer(m.local_addr().unwrap(), "sendrecv");
    r.server.respond(&inv, "200 OK", "peer", extra, &body).await;
    r.server.until(|m| m.is("ACK")).await;
    let call = r.phase(Phase::Active).await;
    assert!(call.since.is_some());
    audio_flows(&r, &m, sdp_port(&inv.body)).await;
    r.phone.key(call.id, '5').await.unwrap();
    r.phone.hangup(call.id);
    let bye = r.server.until(|m| m.is("BYE")).await;
    r.server.respond(&bye, "200 OK", "", "", "").await;
    r.idle().await;
    let c = r.last();
    assert_eq!(
        (c.outcome, c.number.as_str(), c.incoming),
        (Outcome::Answered, "+4930999", false)
    );
}

#[tokio::test]
async fn besetzt_unbekannt_abgebrochen() {
    let mut r = rig().await;
    for (status, outcome) in [
        ("486 Busy Here", Outcome::Busy),
        ("404 Not Found", Outcome::NotFound),
        ("480 Temporarily Unavailable", Outcome::NoAnswer),
        ("603 Decline", Outcome::Declined),
        ("503 Service Unavailable", Outcome::Failed),
    ] {
        let inv = r.dial("123").await;
        r.server.respond(&inv, status, "peer", "", "").await;
        r.idle().await;
        assert_eq!(r.last().outcome, outcome, "{status}");
    }
    // Vor dem Abheben auflegen.
    let inv = r.dial("123").await;
    r.server.respond(&inv, "180 Ringing", "peer", "", "").await;
    let c = r.phase(Phase::Ringing).await;
    r.phone.hangup(c.id);
    let cancel = r.server.until(|m| m.is("CANCEL")).await;
    r.server.respond(&cancel, "200 OK", "peer", "", "").await;
    r.server
        .respond(&inv, "487 Request Terminated", "peer", "", "")
        .await;
    r.idle().await;
    assert_eq!(r.last().outcome, Outcome::Cancelled);
}

#[tokio::test]
async fn ungueltige_nummern() {
    let r = rig().await;
    for n in [
        "",
        "0190@evil.test",
        "1;transport=tcp",
        "12 34",
        "1\r\nVia: x",
        &"9".repeat(41),
    ] {
        assert!(r.phone.dial(n, false).await.is_err(), "{n:?}");
    }
    *r.audio.broken.lock().unwrap() = true;
    assert_eq!(r.phone.dial("1", false).await, Err("Kein Mikrofon.".into()));
    assert!(r.phone.snapshot().call.is_none());
}

#[tokio::test]
async fn annehmen_halten_und_ende_durch_gegenseite() {
    let mut r = rig().await;
    let m = media().await;
    let (t, port) = r.talk("call-a", &m).await;
    audio_flows(&r, &m, port).await;

    // Halten und Fortsetzen.
    let me = r.server.sock.local_addr().unwrap();
    for (n, dir, phase) in [
        (2, "sendonly", Phase::Active),
        (3, "inactive", Phase::Held),
        (4, "sendrecv", Phase::Active),
    ] {
        let body = offer(m.local_addr().unwrap(), dir);
        let phase = if dir == "sendonly" {
            Phase::Held
        } else {
            phase
        };
        r.server
            .send(&request("INVITE", me, "call-a", &t, FROM, n, &body))
            .await;
        let ok = r.server.until(|m| m.status() == 200).await;
        assert!(ok.body.contains("m=audio"), "{ok:?}");
        r.server
            .send(&request("ACK", me, "call-a", &format!("={t}"), FROM, n, ""))
            .await;
        r.phase(phase).await;
    }
    audio_flows(&r, &m, port).await;

    // Ein zweiter Anrufer hört besetzt und steht in der Liste.
    let body = offer(m.local_addr().unwrap(), "sendrecv");
    let second = r.server.invite("call-b", "<sip:200@example.org>", &body);
    r.server.send(&second).await;
    let busy = r.server.until(|m| m.status() >= 300).await;
    assert_eq!(busy.status(), 486);
    r.server
        .send(&request(
            "ACK",
            me,
            "call-b",
            &tag(&busy, "to"),
            "<sip:200@example.org>",
            1,
            "",
        ))
        .await;
    assert_eq!(
        (r.last().number.as_str(), r.last().outcome),
        ("200", Outcome::Missed)
    );
    r.phase(Phase::Active).await;

    r.server
        .send(&request("BYE", me, "call-a", &t, FROM, 5, ""))
        .await;
    r.server.until(|m| m.status() == 200).await;
    r.idle().await;
    assert_eq!(
        (r.last().outcome, r.last().incoming),
        (Outcome::Answered, true)
    );
}

#[tokio::test]
async fn ablehnen_und_verpassen() {
    let mut r = rig().await;
    let me = r.server.sock.local_addr().unwrap();
    let body = offer(me, "sendrecv");
    r.server.send(&r.server.invite("c1", FROM, &body)).await;
    let c = r.phase(Phase::Incoming).await;
    assert!(r.phone.answer(c.id + 1).await.is_err(), "falscher Anruf");
    // Ohne Mikrofon klingelt es weiter, statt stumm abzuheben.
    *r.audio.broken.lock().unwrap() = true;
    assert!(r.phone.answer(c.id).await.is_err());
    r.phase(Phase::Incoming).await;
    r.phone.hangup(c.id);
    let no = r.server.until(|m| m.status() >= 200).await;
    assert_eq!(no.status(), 486);
    r.server
        .send(&request("ACK", me, "c1", &tag(&no, "to"), FROM, 1, ""))
        .await;
    r.idle().await;
    assert_eq!(r.last().outcome, Outcome::Declined);

    r.server.send(&r.server.invite("c2", FROM, &body)).await;
    r.phase(Phase::Incoming).await;
    r.server
        .send(&request("CANCEL", me, "c2", "", FROM, 1, ""))
        .await;
    r.server.until(|m| m.status() == 487).await;
    r.idle().await;
    assert_eq!(r.last().outcome, Outcome::Missed);
    assert_eq!(*r.audio.tone.lock().unwrap(), None);
}

/// Socket mit einer anderen Adresse als der Server, dessen Pakete auf
/// 127.0.0.1 nachweislich ankommen (sonst prüfte der Test nichts).
async fn foreign() -> UdpSocket {
    // macOS kennt auf der Schleife nur 127.0.0.1: Netzadresse des Geräts.
    let ip = if cfg!(target_os = "macos") {
        let s = UdpSocket::bind("0.0.0.0:0").await.unwrap();
        s.connect("192.0.2.1:9").await.unwrap();
        s.local_addr().unwrap().ip()
    } else {
        "127.0.0.2".parse().unwrap()
    };
    let foreign = UdpSocket::bind((ip, 0)).await.unwrap();
    let check = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    foreign
        .send_to(b"x", check.local_addr().unwrap())
        .await
        .unwrap();
    let mut buf = [0u8; 8];
    let (_, from) = tokio::time::timeout(Duration::from_secs(5), check.recv_from(&mut buf))
        .await
        .expect("Paket kommt an")
        .unwrap();
    assert_eq!(from.ip(), ip);
    assert_ne!(from.ip().to_string(), "127.0.0.1");
    foreign
}

/// Anrufe klingeln nur, wenn sie vom eingestellten Server kommen.
#[tokio::test]
async fn fremde_absender_klingeln_nicht() {
    let mut r = rig().await;
    let to = r.server.client.unwrap();
    let foreign = foreign().await;
    let me = foreign.local_addr().unwrap();
    let inv = request(
        "INVITE",
        me,
        "spam",
        "",
        "<sip:100@example.org>",
        1,
        &offer(me, "sendrecv"),
    );
    for _ in 0..3 {
        foreign.send_to(inv.as_bytes(), to).await.unwrap();
    }
    let mut buf = [0u8; 2048];
    let answer = foreign.recv_from(&mut buf);
    r.server
        .during(async {
            let r = tokio::time::timeout(Duration::from_millis(500), answer).await;
            assert!(r.is_err(), "Antwort an Fremde");
        })
        .await;
    assert!(r.phone.snapshot().call.is_none());
    assert!(r.log.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unbrauchbare_anfragen() {
    let mut r = rig().await;
    let me = r.server.sock.local_addr().unwrap();
    // Nur Video bzw. verschlüsselter Ton: ablehnen, nicht klingeln.
    let srtp = offer(me, "sendrecv").replace("RTP/AVP", "RTP/SAVP");
    r.server.send(&r.server.invite("x1", FROM, &srtp)).await;
    let no = r.server.until(|m| m.status() >= 200).await;
    assert_eq!(no.status(), 488);
    r.server
        .send(&request("ACK", me, "x1", &tag(&no, "to"), FROM, 1, ""))
        .await;
    r.server
        .send(&request("OPTIONS", me, "x2", "", FROM, 1, ""))
        .await;
    assert_eq!(r.server.until(|m| m.status() > 0).await.status(), 200);
    r.server
        .send(&request("BYE", me, "x3", "weg", FROM, 1, ""))
        .await;
    assert_eq!(r.server.until(|m| m.status() > 0).await.status(), 481);
    r.server
        .send(&request("MESSAGE", me, "x4", "", FROM, 1, ""))
        .await;
    assert_eq!(r.server.until(|m| m.status() > 0).await.status(), 405);
    // Müll: weiterhin angemeldet und bereit.
    for g in [
        &b"\0\xff\xfe"[..],
        b"INVITE\r\n\r\n",
        b"SIP/2.0 200 OK\r\n\r\n",
    ] {
        r.server
            .sock
            .send_to(g, r.server.client.unwrap())
            .await
            .unwrap();
    }
    assert!(r.phone.snapshot().call.is_none());
    r.server
        .send(&r.server.invite("x5", FROM, &offer(me, "sendrecv")))
        .await;
    r.phase(Phase::Incoming).await;
}

// ---------------------------------------------------- TCP, TLS und SRTP

/// Nimmt TCP bzw. TLS an und reicht jede Nachricht an den nachgebildeten
/// Server weiter.
struct Front {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
    /// Jede Änderung trennt alle Verbindungen.
    cut: watch::Sender<u32>,
}

impl Front {
    async fn new(server: &Server, tls: Option<Arc<rustls::ServerConfig>>) -> Front {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (cut, cut_rx) = watch::channel(0);
        let (to, log) = (server.sock.local_addr().unwrap(), Arc::clone(&seen));
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let (log, mut cut, tls) = (Arc::clone(&log), cut_rx.clone(), tls.clone());
                cut.borrow_and_update();
                tokio::spawn(async move {
                    let work = async {
                        match tls {
                            None => bridge(s, "TCP", to, &log).await,
                            Some(c) => {
                                if let Ok(s) = tokio_rustls::TlsAcceptor::from(c).accept(s).await {
                                    bridge(s, "TLS", to, &log).await;
                                }
                            }
                        }
                    };
                    tokio::select! {
                        () = work => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        Front { port, seen, cut }
    }

    fn cut(&self) {
        self.cut.send_modify(|n| *n += 1);
    }

    fn count(&self, method: &str) -> usize {
        let v = self.seen.lock().unwrap();
        v.iter().filter(|m| m.starts_with(method)).count()
    }
}

async fn bridge(
    s: impl AsyncRead + AsyncWrite,
    name: &str,
    to: SocketAddr,
    log: &Mutex<Vec<String>>,
) {
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (mut rd, mut wr) = tokio::io::split(s);
    let (mut acc, mut a, mut b) = (Vec::new(), vec![0u8; 65_536], vec![0u8; 65_536]);
    loop {
        tokio::select! {
            r = rd.read(&mut a) => {
                let Ok(n @ 1..) = r else { return };
                acc.extend_from_slice(&a[..n]);
                while let Some(len) = message(&mut acc) {
                    let m: Vec<u8> = acc.drain(..len).collect();
                    log.lock().unwrap().push(String::from_utf8(m.clone()).unwrap());
                    udp.send_to(&m, to).await.unwrap();
                }
            }
            r = udp.recv(&mut b) => {
                let text = String::from_utf8(b[..r.unwrap()].to_vec()).unwrap();
                let text = text.replace("SIP/2.0/UDP", &format!("SIP/2.0/{name}"));
                if wr.write_all(text.as_bytes()).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Länge der ersten vollständigen Nachricht; Lebenszeichen fallen weg.
fn message(acc: &mut Vec<u8>) -> Option<usize> {
    while acc.starts_with(b"\r\n") {
        acc.drain(..2);
    }
    let head = acc.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let text = std::str::from_utf8(&acc[..head]).unwrap().to_lowercase();
    let len: usize = text
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .map_or(0, |v| v.trim().parse().unwrap());
    (acc.len() >= head + len).then_some(head + len)
}

fn trust(ca: &TestCa) -> Transport {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.root()).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Transport::Tls(Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

async fn tls_rig(srtp: bool) -> (Rig, Front) {
    let ca = TestCa::new("SIP Test-CA");
    let server = Server::new().await;
    let front = Front::new(&server, Some(ca.server_config(&["localhost"]))).await;
    let account = Account {
        server: "localhost".into(),
        port: front.port,
        transport: trust(&ca),
        srtp,
        ..server.account()
    };
    (rig_with(server, account).await, front)
}

async fn tcp_rig() -> (Rig, Front) {
    let server = Server::new().await;
    let front = Front::new(&server, None).await;
    let account = Account {
        port: front.port,
        transport: Transport::Tcp,
        ..server.account()
    };
    (rig_with(server, account).await, front)
}

#[tokio::test]
async fn telefonieren_ueber_tcp_und_tls() {
    for (name, (mut r, front)) in [("TCP", tcp_rig().await), ("TLS", tls_rig(false).await)] {
        // Anmeldung und Via nennen die Verbindungsart, sonst käme der Anruf
        // über UDP zurück.
        {
            let v = front.seen.lock().unwrap();
            let reg = v.iter().find(|m| m.starts_with("REGISTER")).unwrap();
            assert!(reg.contains(&format!("Via: SIP/2.0/{name} ")), "{reg}");
            let c = reg.lines().find(|l| l.starts_with("Contact:")).unwrap();
            let param = format!("transport={name}").to_lowercase();
            assert!(c.to_lowercase().contains(&param), "{c}");
        }
        let m = media().await;
        let (t, port) = r.talk("in", &m).await;
        audio_flows(&r, &m, port).await;
        let me = r.server.sock.local_addr().unwrap();
        r.server
            .send(&request("BYE", me, "in", &t, FROM, 5, ""))
            .await;
        r.server.until(|m| m.status() == 200).await;
        r.idle().await;

        let inv = r.dial("+4930999").await;
        let body = offer(m.local_addr().unwrap(), "sendrecv");
        let extra = format!("Contact: <sip:x@127.0.0.1:{}>\r\n", front.port);
        r.server
            .respond(&inv, "200 OK", "peer", &extra, &body)
            .await;
        r.server.until(|m| m.is("ACK")).await;
        let call = r.phase(Phase::Active).await;
        assert!(!call.encrypted);
        r.phone.hangup(call.id);
        let bye = r.server.until(|m| m.is("BYE")).await;
        r.server.respond(&bye, "200 OK", "", "", "").await;
        r.idle().await;
        assert_eq!(r.last().outcome, Outcome::Answered);
        let p = Arc::clone(&r.phone);
        r.server.during(async move { p.stop().await }).await;
        assert_eq!(r.server.logouts, 1);
    }
}

/// Ohne gültiges Zertifikat geht nichts hinaus: keine Anmeldung, auch nicht
/// ersatzweise unverschlüsselt.
#[tokio::test]
async fn falsches_zertifikat() {
    let (ca, other) = (TestCa::new("SIP Test-CA"), TestCa::new("Fremde CA"));
    for (config, trusted) in [
        (ca.server_config(&["sip.example.org"]), &ca),
        (other.server_config(&["localhost"]), &ca),
    ] {
        let mut server = Server::new().await;
        let front = Front::new(&server, Some(config)).await;
        let account = Account {
            server: "localhost".into(),
            port: front.port,
            transport: trust(trusted),
            ..server.account()
        };
        let phone = Phone::start(
            account,
            Arc::new(FakeAudio::default()),
            Arc::new(Log::default()),
        );
        let failed = |s: &Snapshot| matches!(s.registration, Registration::Failed { .. });
        let s = server.during(wait(&phone, failed)).await;
        let Registration::Failed { rejected, reason } = s.registration else {
            unreachable!()
        };
        assert!(!rejected && reason.contains("Zertifikat"), "{reason}");
        server
            .during(tokio::time::sleep(Duration::from_millis(3_000)))
            .await;
        assert_eq!(server.registers, 0);
        assert!(front.seen.lock().unwrap().is_empty());
        assert!(phone.dial("1", false).await.is_err());
    }
}

/// Spricht der Server kein TLS, wird nicht auf TCP oder UDP ausgewichen.
#[tokio::test]
async fn kein_ausweichen_ohne_tls() {
    let mut server = Server::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let account = Account {
        server: "localhost".into(),
        port: listener.local_addr().unwrap().port(),
        transport: trust(&TestCa::new("SIP Test-CA")),
        ..server.account()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut b = [0u8; 4096];
            let n = s.read(&mut b).await.unwrap_or(0);
            log.lock().unwrap().extend_from_slice(&b[..n]);
            let _ = s.write_all(b"SIP/2.0 400 Bad Request\r\n\r\n").await;
        }
    });
    let phone = Phone::start(
        account,
        Arc::new(FakeAudio::default()),
        Arc::new(Log::default()),
    );
    let failed = |s: &Snapshot| matches!(s.registration, Registration::Failed { .. });
    server.during(wait(&phone, failed)).await;
    server
        .during(tokio::time::sleep(Duration::from_millis(2_500)))
        .await;
    assert_eq!(server.registers, 0);
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty() && !seen.windows(8).any(|w| w == b"REGISTER"));
}

#[tokio::test]
async fn abriss_der_verbindung() {
    let (mut r, front) = tls_rig(false).await;
    // Ohne Gespräch: als Fehler sichtbar, dann von selbst wieder da.
    // Der Zustand kann kürzer bestehen als eine Abfrage dauert: aus den
    // Meldungen lesen statt abfragen.
    let log = Arc::clone(&r.log);
    let failed = async || {
        let seen = async {
            loop {
                let v = std::mem::take(&mut *log.1.lock().unwrap());
                if v.iter().any(|r| matches!(r, Registration::Failed { .. })) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(WAIT, seen).await.expect("kein Abriss");
    };
    front.cut();
    r.server.during(failed()).await;
    let online = |s: &Snapshot| s.registration == Registration::Online;
    let p = Arc::clone(&r.phone);
    r.server.during(wait(&p, online)).await;

    // Im Gespräch: Ton läuft weiter, Auflegen kommt über die neue Verbindung an.
    let m = media().await;
    let (_, port) = r.talk("in", &m).await;
    front.cut();
    r.server.during(failed()).await;
    r.server.during(wait(&p, online)).await;
    let c = r.phase(Phase::Active).await;
    audio_flows(&r, &m, port).await;
    r.phone.hangup(c.id);
    let bye = r.server.until(|m| m.is("BYE")).await;
    r.server.respond(&bye, "200 OK", "", "", "").await;
    r.idle().await;
    // Danach gilt die neue Verbindung weiter, ohne erneuten Aufbau.
    let before = front.count("REGISTER");
    r.server
        .during(tokio::time::sleep(Duration::from_millis(2_500)))
        .await;
    assert_eq!(front.count("REGISTER"), before);
    assert_eq!(p.snapshot().registration, Registration::Online);
}

/// Lehnt der Server das Passwort ab und trennt sofort, wird es nicht als
/// Netzfehler wiederholt versucht.
#[tokio::test]
async fn ablehnung_mit_trennung() {
    let mut server = Server::new().await;
    let front = Front::new(&server, None).await;
    let account = Account {
        port: front.port,
        transport: Transport::Tcp,
        password: Zeroizing::new(random()),
        ..server.account()
    };
    let phone = Phone::start(
        account,
        Arc::new(FakeAudio::default()),
        Arc::new(Log::default()),
    );
    let rejected =
        |s: &Snapshot| matches!(s.registration, Registration::Failed { rejected: true, .. });
    server.during(wait(&phone, rejected)).await;
    front.cut();
    let before = server.registers;
    server
        .during(tokio::time::sleep(Duration::from_secs(4)))
        .await;
    assert_eq!(server.registers, before);
}

fn srtp_offer(at: SocketAddr, tag: u32, key: Key) -> String {
    offer(at, "sendrecv").replace("RTP/AVP", "RTP/SAVP")
        + &format!("a=crypto:{}\r\n", Crypto { tag, key }.line())
}

fn crypto(body: &str) -> Crypto {
    let l = body.lines().find_map(|l| l.strip_prefix("a=crypto:"));
    Crypto::parse(l.expect("kein Schlüssel")).unwrap()
}

/// Wie [`audio_flows`], verschlüsselt mit den vereinbarten Schlüsseln.
async fn secure_audio(rig: &Rig, media: &UdpSocket, port: u16, phone: Key, peer: Key) {
    let mut rx = Unprotect::new(phone);
    let mut buf = [0u8; 2048];
    let loud = async {
        loop {
            let (n, _) = media.recv_from(&mut buf).await.unwrap();
            let clear = rx.packet(&buf[..n]).expect("nicht verschlüsselt");
            let p = rtp::parse(&clear).unwrap();
            if Codec::Pcma.decode(p.payload).iter().any(|s| *s > 7_000) {
                break;
            }
        }
    };
    tokio::time::timeout(WAIT, loud).await.expect("kein Ton");
    let speaker = rig
        .audio
        .open
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .speaker
        .clone();
    let mut tx = Protect::new(&peer).unwrap();
    let mut s = rtp::Sender::new();
    for _ in 0..12 {
        let p = s.packet(8, false, 0, &Codec::Pcma.encode(&[8_000; 160]));
        let p = tx.packet(&p).unwrap();
        media.send_to(&p, ("127.0.0.1", port)).await.unwrap();
    }
    let heard = async {
        while !speaker.take(160).iter().any(|s| *s > 7_000) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(WAIT, heard)
        .await
        .expect("kein Ton gehört");
}

#[tokio::test]
async fn verschluesseltes_gespraech() {
    let (mut r, _front) = tls_rig(true).await;
    let m = media().await;
    let at = m.local_addr().unwrap();
    let me = r.server.sock.local_addr().unwrap();

    // Ausgehend.
    let inv = r.dial("+4930999").await;
    assert!(inv.body.contains(" RTP/SAVP ") && !inv.body.contains("RTP/AVP"));
    let peer = Key::random().unwrap();
    let body = srtp_offer(at, crypto(&inv.body).tag, peer);
    let extra = "Contact: <sip:x@127.0.0.1>\r\n";
    r.server.respond(&inv, "200 OK", "peer", extra, &body).await;
    r.server.until(|m| m.is("ACK")).await;
    let call = r.phase(Phase::Active).await;
    assert!(call.encrypted);
    let own = crypto(&inv.body).key;
    secure_audio(&r, &m, sdp_port(&inv.body), own, peer).await;
    r.phone.hangup(call.id);
    let bye = r.server.until(|m| m.is("BYE")).await;
    r.server.respond(&bye, "200 OK", "", "", "").await;
    r.idle().await;

    // Eingehend; jedes Gespräch hat einen neuen Schlüssel.
    let m = media().await;
    let at = m.local_addr().unwrap();
    let peer = Key::random().unwrap();
    r.server
        .send(&r.server.invite("s1", FROM, &srtp_offer(at, 4, peer)))
        .await;
    let c = r.phase(Phase::Incoming).await;
    r.phone.rule(c.id, Rule::Open);
    r.phone.answer(c.id).await.unwrap();
    let ok = r.server.until(|m| m.status() == 200).await;
    let mine = crypto(&ok.body);
    assert_eq!(mine.tag, 4);
    assert!(mine.key != own && mine.key != peer);
    let t = tag(&ok, "to");
    let ack = |n| request("ACK", me, "s1", &format!("={t}"), FROM, n, "");
    r.server.send(&ack(1)).await;
    secure_audio(&r, &m, sdp_port(&ok.body), mine.key, peer).await;

    // Ein laufendes Gespräch lässt sich nicht auf unverschlüsselt umstellen.
    let plain = offer(at, "sendrecv");
    r.server
        .send(&request("INVITE", me, "s1", &t, FROM, 2, &plain))
        .await;
    assert_eq!(r.server.until(|m| m.status() >= 200).await.status(), 488);
    let peer = Key::random().unwrap();
    r.server
        .send(&request(
            "INVITE",
            me,
            "s1",
            &t,
            FROM,
            3,
            &srtp_offer(at, 1, peer),
        ))
        .await;
    let ok = r
        .server
        .until(|m| m.status() == 200 && m.get("cseq").starts_with('3'))
        .await;
    r.server.send(&ack(3)).await;
    assert_eq!(crypto(&ok.body).key, mine.key);
    r.phase(Phase::Active).await;
    secure_audio(&r, &m, sdp_port(&ok.body), mine.key, peer).await;
}

/// Verlangt der Nutzer Verschlüsselung, kommt ohne sie kein Gespräch zustande.
#[tokio::test]
async fn unverschluesseltes_gespraech_wird_abgelehnt() {
    let (mut r, _front) = tls_rig(true).await;
    let me = r.server.sock.local_addr().unwrap();
    let plain = offer(me, "sendrecv");
    r.server.send(&r.server.invite("p1", FROM, &plain)).await;
    let no = r.server.until(|m| m.status() >= 200).await;
    assert_eq!(no.status(), 488);
    r.server
        .send(&request("ACK", me, "p1", &tag(&no, "to"), FROM, 1, ""))
        .await;
    assert!(r.phone.snapshot().call.is_none());
    assert_eq!((r.last().outcome, r.last().seconds), (Outcome::Missed, 0));

    let inv = r.dial("123").await;
    let extra = "Contact: <sip:x@127.0.0.1>\r\n";
    r.server
        .respond(&inv, "200 OK", "peer", extra, &plain)
        .await;
    let bye = r.server.until(|m| m.is("BYE")).await;
    r.server.respond(&bye, "200 OK", "", "", "").await;
    r.idle().await;
    assert_eq!(r.last().outcome, Outcome::Failed);
}

/// Eine geforderte Ende-zu-Ende-Verschlüsselung hält das Mikrofon zurück,
/// bis sie steht oder der Nutzer sie aufgibt; der Stand kommt im Gespräch an.
#[tokio::test]
async fn ende_zu_ende_verlangt() {
    let mut r = rig().await;
    let m = media().await;
    let inv = r.dial_with("+4930999", true).await;
    let extra = "Contact: <sip:x@127.0.0.1>\r\n";
    let body = offer(m.local_addr().unwrap(), "sendrecv");
    r.server.respond(&inv, "200 OK", "peer", extra, &body).await;
    r.server.until(|m| m.is("ACK")).await;
    let c = r.phase(Phase::Active).await;
    // Das nachgebildete Gegenüber antwortet nicht.
    assert!(!loud(&r, &m).await, "Mikrofon ohne Verschlüsselung");
    assert_eq!(e2e(&r), E2e::Pending { held: true });
    // Auch keine Tastentöne.
    assert!(r.phone.key(c.id, '1').await.is_err());
    r.phone.release(c.id);
    assert!(loud(&r, &m).await, "Mikrofon bleibt aus");
    assert_eq!(e2e(&r), E2e::Off);
    r.phone.key(c.id, '1').await.unwrap();
}

fn e2e(r: &Rig) -> E2e {
    r.phone.snapshot().call.unwrap().e2e
}

/// Geht in der nächsten halben Sekunde Ton vom Mikrofon hinaus?
async fn loud(r: &Rig, m: &UdpSocket) -> bool {
    let mic = r.audio.open.lock().unwrap().as_ref().unwrap().mic.clone();
    let mut b = [0u8; 2048];
    // Schon verschickte Pakete zählen nicht.
    tokio::time::sleep(Duration::from_millis(60)).await;
    while m.try_recv(&mut b).is_ok() {}
    mic.push(&vec![8_000; 16_000]);
    let mut heard = false;
    for _ in 0..25 {
        let n = tokio::time::timeout(WAIT, m.recv(&mut b)).await;
        let p = rtp::parse(&b[..n.expect("kein Paket").unwrap()]).unwrap();
        heard |= p.payload_type == 8 && Codec::Pcma.decode(p.payload).iter().any(|s| s.abs() > 100);
    }
    heard
}

/// Gesperrt angenommen, später entsperrt: Solange nicht feststeht, was für
/// den Anrufer gilt, bleibt das Mikrofon aus. Eine dann erkannte Pflicht gilt
/// voll, auch wenn der Nutzer inzwischen ohne gesprochen hat.
#[tokio::test]
async fn vorgabe_erst_im_gespraech_bekannt() {
    let mut r = rig().await;
    let m = media().await;
    // Ohne jede Antwort der App.
    let (t, _) = r.talk_with("v1", &m, None).await;
    let id = r.phone.snapshot().call.unwrap().id;
    assert!(!loud(&r, &m).await, "Mikrofon vor der Prüfung");
    // Pflicht erkannt; eine nachträgliche Freigabe schwächt sie nicht ab.
    r.phone.rule(id, Rule::Required);
    r.phone.rule(id, Rule::Open);
    assert!(!loud(&r, &m).await, "Pflicht abgeschwächt");
    assert_eq!(e2e(&r), E2e::Pending { held: true });
    // Halten und Fortsetzen ändert daran nichts.
    let me = r.server.sock.local_addr().unwrap();
    for (n, dir, phase) in [(2, "inactive", Phase::Held), (3, "sendrecv", Phase::Active)] {
        let body = offer(m.local_addr().unwrap(), dir);
        r.server
            .send(&request("INVITE", me, "v1", &t, FROM, n, &body))
            .await;
        r.server.until(|m| m.status() == 200).await;
        r.server
            .send(&request("ACK", me, "v1", &format!("={t}"), FROM, n, ""))
            .await;
        r.phase(phase).await;
    }
    assert!(!loud(&r, &m).await, "Mikrofon nach dem Halten");
    r.phone.release(id);
    assert!(loud(&r, &m).await);
    r.phone.rule(id, Rule::Required);
    assert!(!loud(&r, &m).await, "Pflicht nach Freigabe übergangen");
}

/// Kein Schalter am Kontakt: Nach der Prüfung läuft das Gespräch wie sonst.
#[tokio::test]
async fn ohne_vorgabe_frei() {
    let mut r = rig().await;
    let m = media().await;
    r.talk_with("v2", &m, None).await;
    assert!(!loud(&r, &m).await);
    let id = r.phone.snapshot().call.unwrap().id;
    r.phone.rule(id, Rule::Open);
    assert!(loud(&r, &m).await);
    assert_eq!(e2e(&r), E2e::Off);
}
