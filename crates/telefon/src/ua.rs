//! SIP-Endgerät (RFC 3261) auf Grundlage von `rsipstack`.
//!
//! Ein Auftrag verwaltet Anmeldung und Gespräch. Alle Wartezeiten laufen in
//! Nebenaufträgen, die ihr Ergebnis als [`Event`] zurückmelden.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rsipstack::dialog::DialogId;
use rsipstack::dialog::authenticate::Credential;
use rsipstack::dialog::dialog::{DialogState, DialogStateReceiver, DialogStateSender};
use rsipstack::dialog::dialog_layer::DialogLayer;
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::dialog::registration::Registration as SipRegistration;
use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::uri::{Auth, Host, parse_uri};
use rsipstack::sip::{
    Header, HostWithPort, Method, Param, Request, StatusCode, Transport as SipTransport, Uri,
};
use rsipstack::transaction::endpoint::{Endpoint, TargetLocator};
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transaction::{EndpointBuilder, TransactionReceiver};
use rsipstack::transport::stream::StreamConnection;
use rsipstack::transport::tcp::TcpConnection;
use rsipstack::transport::tls::TlsConnection;
use rsipstack::transport::udp::UdpConnection;
use rsipstack::transport::{SipAddr, SipConnection, TransportLayer};
use rustls::pki_types::ServerName;
use serde::Serialize;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::audio::{Audio, CallAudio, Tone};
use crate::e2e::{E2e, Rule, Secure};
use crate::identity::{self, Identity};
use crate::media::{Control, Media};
use crate::sdp::{self, Remote};
use crate::srtp::Key;

/// Gewünschte Dauer der Anmeldung.
const EXPIRES: u32 = 300;
/// Verlängert wird spätestens nach dieser Zeit, damit ein Ausfall des Servers
/// bald in der Statusanzeige steht.
const RENEW_LIMIT: u32 = 60;
/// Hält die NAT-Zuordnung offen, damit Anrufe ankommen.
const KEEPALIVE: Duration = Duration::from_secs(20);
/// Prüftakt für Netzwechsel und Ruhezustand.
const NET_CHECK: Duration = Duration::from_secs(10);
/// Ein Anruf klingelt höchstens so lange, auch wenn der Abbruch verloren geht.
const RING_LIMIT: Duration = Duration::from_secs(180);
/// Anzeige des Ergebnisses bzw. Besetztton nach einem Anruf.
const BUSY_TONE: Duration = Duration::from_secs(3);
/// Höchstdauer für Verbindungsaufbau bzw. TLS-Handshake je Adresse.
const CONNECT_LIMIT: Duration = Duration::from_secs(8);
/// Nach einem Abriss noch auf eine schon gelesene Antwort warten: Eine
/// Ablehnung des Passworts darf nicht als Netzfehler wiederholt werden.
const DROP_GRACE: Duration = Duration::from_secs(1);
/// Abstand der Versuche, die Verbindung im Gespräch neu aufzubauen.
const RELINK: Duration = Duration::from_secs(5);
const USER_AGENT: &str = "Secure-Mailclient";

/// Verbindung zum SIP-Server. Sie wird nie selbsttätig gewechselt, auch nicht
/// nach einem Fehler.
#[derive(Clone, Default)]
pub enum Transport {
    #[default]
    Udp,
    Tcp,
    /// Verschlüsselt. Zertifikat und Servername prüft die übergebene
    /// Konfiguration.
    Tls(Arc<rustls::ClientConfig>),
}

impl Transport {
    fn sip(&self) -> SipTransport {
        match self {
            Transport::Udp => SipTransport::Udp,
            Transport::Tcp => SipTransport::Tcp,
            Transport::Tls(_) => SipTransport::Tls,
        }
    }

    fn default_port(&self) -> u16 {
        match self {
            Transport::Tls(_) => 5061,
            _ => 5060,
        }
    }

    /// Zusatz für Adressen im SIP-Kopf; UDP ist dort der Standard.
    fn params(&self) -> Vec<Param> {
        match self {
            Transport::Udp => Vec::new(),
            t => vec![Param::Transport(t.sip())],
        }
    }
}

/// Zugang beim Anbieter; bereits geprüft.
#[derive(Clone)]
pub struct Account {
    /// Server für Anmeldung und Anrufe (Name oder IP-Adresse).
    pub server: String,
    pub port: u16,
    pub transport: Transport,
    /// Nur verschlüsselte Gespräche (SRTP). Der Schlüssel steht im SIP, daher
    /// nur mit [`Transport::Tls`].
    pub srtp: bool,
    /// SIP-Domain, falls sie vom Server abweicht.
    pub domain: Option<String>,
    pub username: String,
    /// Benutzername der Anmeldung, falls abweichend.
    pub auth_username: Option<String>,
    pub password: Zeroizing<String>,
    pub display_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Registration {
    #[default]
    Off,
    Connecting,
    Online,
    /// Es wird weiter versucht, außer der Server lehnt den Zugang ab.
    Failed {
        rejected: bool,
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Eingehend, noch nicht angenommen.
    Incoming,
    /// Angenommen, Ton wird geöffnet.
    Answering,
    /// Ausgehend, noch keine Antwort.
    Dialing,
    /// Ausgehend, es klingelt.
    Ringing,
    Active,
    /// Vom Gegenüber gehalten.
    Held,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallInfo {
    pub id: u64,
    pub incoming: bool,
    /// Rufnummer; leer: unterdrückt.
    pub number: String,
    /// Name, den das Netz mitliefert (nicht vertrauenswürdig).
    pub remote_name: Option<String>,
    pub phase: Phase,
    /// Unix-Zeit der Annahme.
    pub since: Option<i64>,
    pub muted: bool,
    /// Ton bis zum Anbieter verschlüsselt (SRTP).
    pub encrypted: bool,
    /// Ton bis zur Gegenstelle verschlüsselt.
    pub e2e: E2e,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Answered,
    Missed,
    Declined,
    Cancelled,
    Busy,
    NoAnswer,
    NotFound,
    Failed,
}

/// Beendeter Anruf für die Anrufliste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRecord {
    pub id: u64,
    pub incoming: bool,
    pub number: String,
    pub remote_name: Option<String>,
    /// Unix-Zeit des Beginns.
    pub at: i64,
    pub seconds: u32,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub registration: Registration,
    pub call: Option<CallInfo>,
}

/// Empfängt Änderungen; darf nicht blockieren.
pub trait Observer: Send + Sync + 'static {
    fn changed(&self, s: &Snapshot);
    fn ended(&self, r: &CallRecord);
}

type Change = Box<dyn FnOnce(&mut Secure) + Send>;
type Reply = oneshot::Sender<Result<(), String>>;

enum Cmd {
    /// `bool`: nur Ende-zu-Ende verschlüsselt sprechen.
    Dial(String, bool, Reply),
    Answer(u64, Reply),
    Hangup(u64),
    Mute(u64, bool),
    Secure(u64, Change),
    Key(u64, char, Reply),
    Retry,
    Stop(oneshot::Sender<()>),
}

/// Laufendes Telefon. Verwerfen beendet es ohne Abmeldung; geordnet geht es
/// mit [`Phone::stop`].
pub struct Phone {
    tx: mpsc::UnboundedSender<Cmd>,
    state: watch::Receiver<Snapshot>,
}

const GONE: &str = "Das Telefon ist nicht aktiv.";

impl Phone {
    /// Startet Anmeldung und Annahme von Anrufen (in einer Tokio-Laufzeit).
    pub fn start(account: Account, audio: Arc<dyn Audio>, observer: Arc<dyn Observer>) -> Phone {
        let (tx, rx) = mpsc::unbounded_channel();
        let (state_tx, state) = watch::channel(Snapshot::default());
        tokio::spawn(supervise(account, audio, observer, rx, state_tx));
        Phone { tx, state }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.state.borrow().clone()
    }

    async fn ask(&self, f: impl FnOnce(Reply) -> Cmd) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(f(tx)).map_err(|_| GONE.to_owned())?;
        rx.await.unwrap_or_else(|_| Err(GONE.into()))
    }

    /// Wählt eine Nummer (nur Ziffern, `+`, `*`, `#`). `secure`: nur
    /// Ende-zu-Ende verschlüsselt ([`Rule::Required`]).
    pub async fn dial(&self, number: &str, secure: bool) -> Result<(), String> {
        let n = number.to_owned();
        self.ask(|r| Cmd::Dial(n, secure, r)).await
    }

    pub async fn answer(&self, id: u64) -> Result<(), String> {
        self.ask(|r| Cmd::Answer(id, r)).await
    }

    /// Auflegen, abbrechen oder ablehnen.
    pub fn hangup(&self, id: u64) {
        let _ = self.tx.send(Cmd::Hangup(id));
    }

    pub fn mute(&self, id: u64, on: bool) {
        let _ = self.tx.send(Cmd::Mute(id, on));
    }

    fn change(&self, id: u64, f: impl FnOnce(&mut Secure) + Send + 'static) {
        let _ = self.tx.send(Cmd::Secure(id, Box::new(f)));
    }

    /// Fragt die Gegenseite nach Ende-zu-Ende-Verschlüsselung oder stimmt
    /// ihrer Anfrage zu.
    pub fn secure(&self, id: u64) {
        self.change(id, |s| s.request(false));
    }

    /// Vorgabe des Kontakts, auch schon vor der Annahme. Ein eingehender
    /// Anruf beginnt mit [`Rule::Unknown`]: Ohne diesen Aufruf bleibt sein
    /// Mikrofon aus.
    pub fn rule(&self, id: u64, rule: Rule) {
        self.change(id, move |s| s.rule(rule));
    }

    /// Eigener Ausweis und gespeicherte Schlüssel des Kontakts
    /// ([`Secure::identify`]).
    pub fn identify(&self, id: u64, own: Option<Arc<Identity>>, known: Option<Vec<identity::Key>>) {
        self.change(id, move |s| s.identify(own, known));
    }

    /// Trotz fehlendem oder anderem Schlüssel verschlüsselt sprechen.
    pub fn proceed(&self, id: u64, code: String) {
        self.change(id, move |s| s.proceed(&code));
    }

    /// Bewusst unverschlüsselt weitersprechen.
    pub fn release(&self, id: u64) {
        self.change(id, Secure::release);
    }

    /// Anfrage der Gegenseite ablehnen.
    pub fn decline(&self, id: u64) {
        self.change(id, Secure::decline);
    }

    /// Ergebnis des Codevergleichs. Abweichend: Es geht kein Ton mehr hinaus
    /// oder herein.
    pub fn compared(&self, id: u64, code: String, same: bool) {
        self.change(id, move |s| s.compared(&code, same));
    }

    pub async fn key(&self, id: u64, key: char) -> Result<(), String> {
        self.ask(|r| Cmd::Key(id, key, r)).await
    }

    /// Nach einem Fehler sofort neu anmelden.
    pub fn retry(&self) {
        let _ = self.tx.send(Cmd::Retry);
    }

    /// Auflegen, abmelden, beenden (höchstens einige Sekunden).
    pub async fn stop(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Cmd::Stop(tx)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(4), rx).await;
        }
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    // 52 Bit: in der Oberfläche als Zahl darstellbar.
    u64::from_be_bytes(b) >> 12
}

// --------------------------------------------------------------- Rahmen

/// Wie ein Verbindungsabschnitt endete.
enum End {
    /// Aufrufer, der auf das Ende wartet.
    Stop(Option<oneshot::Sender<()>>),
    /// Neu aufbauen nach dieser Zeit; `None`: erst auf Anforderung.
    Restart(Option<Duration>),
}

async fn supervise(
    account: Account,
    audio: Arc<dyn Audio>,
    observer: Arc<dyn Observer>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    state: watch::Sender<Snapshot>,
) {
    let publish = Publisher { observer, state };
    let mut failures = 0u32;
    loop {
        // Nach einem Fehler bleibt er stehen, bis ein Versuch gelingt: Sonst
        // stünde bei einem Ausfall meist „wird verbunden“ da.
        if failures == 0 {
            publish.registration(Registration::Connecting);
        }
        let end = match Session::open(&account, &audio, &publish).await {
            Ok(mut s) => {
                let end = s.run(&mut rx).await;
                if s.was_online {
                    failures = 0;
                }
                s.close().await;
                end
            }
            Err(reason) => {
                publish.registration(Registration::Failed {
                    rejected: false,
                    reason,
                });
                End::Restart(Some(Duration::ZERO))
            }
        };
        let wait = match end {
            End::Stop(done) => {
                publish.registration(Registration::Off);
                if let Some(d) = done {
                    let _ = d.send(());
                }
                return;
            }
            End::Restart(None) => None,
            End::Restart(Some(min)) => {
                failures += 1;
                // 2, 4, 8 … höchstens 120 Sekunden; Netzwechsel sofort.
                let back = Duration::from_secs(1 << failures.min(7)).min(Duration::from_secs(120));
                Some(if failures == 1 { min } else { back.max(min) })
            }
        };
        let deadline = wait.map(|w| Instant::now() + w);
        loop {
            let sleep = async {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = sleep => break,
                c = rx.recv() => match c {
                    None => {
                        publish.registration(Registration::Off);
                        return;
                    }
                    Some(Cmd::Stop(done)) => {
                        publish.registration(Registration::Off);
                        let _ = done.send(());
                        return;
                    }
                    Some(Cmd::Retry) => {
                        failures = 0;
                        break;
                    }
                    Some(Cmd::Dial(_, _, r) | Cmd::Answer(_, r) | Cmd::Key(_, _, r)) => {
                        let _ = r.send(Err("Das Telefon ist nicht angemeldet.".into()));
                    }
                    Some(Cmd::Hangup(_) | Cmd::Mute(..) | Cmd::Secure(..)) => {}
                }
            }
        }
    }
}

struct Publisher {
    observer: Arc<dyn Observer>,
    state: watch::Sender<Snapshot>,
}

impl Publisher {
    fn set(&self, f: impl FnOnce(&mut Snapshot)) {
        let changed = self.state.send_if_modified(|s| {
            let old = s.clone();
            f(s);
            *s != old
        });
        if changed {
            let s = self.state.borrow().clone();
            self.observer.changed(&s);
        }
    }

    fn registration(&self, r: Registration) {
        self.set(|s| s.registration = r);
    }
}

// ---------------------------------------------------------- Verbindung

/// Lenkt jede eigene Anfrage zum eingestellten Server; Adressen aus fremden
/// Nachrichten (Contact, Route) bestimmen nie ein Ziel.
struct ToServer(SipAddr);

#[async_trait::async_trait]
impl TargetLocator for ToServer {
    async fn locate(&self, _: &Uri) -> rsipstack::Result<SipAddr> {
        Ok(self.0.clone())
    }
}

enum Event {
    Registered {
        result: Result<u32, Failure>,
        contact: Option<HostWithPort>,
    },
    /// Ergebnis eines ausgehenden Anrufs: Statuscode und Beschreibung.
    Invited(u64, Result<(u16, Vec<u8>), ()>),
    AudioReady(u64, Result<CallAudio, String>),
    MediaLost(u64),
    /// Stand der Ende-zu-Ende-Verschlüsselung.
    Secured(u64, E2e),
    /// Verbindung im Gespräch neu aufgebaut.
    Linked(Link),
}

struct Failure {
    rejected: bool,
    reason: String,
}

struct Call {
    info: CallInfo,
    at: i64,
    dialog: InviteDialog,
    call_id: String,
    socket: Arc<UdpSocket>,
    local: SocketAddr,
    session: u64,
    version: u64,
    /// Schlüssel der eigenen Tonpakete; `None`: unverschlüsselt.
    key: Option<Key>,
    remote: Option<Remote>,
    /// Ende-zu-Ende-Verschlüsselung, bis die Übertragung sie übernimmt.
    e2e: Secure,
    audio: Option<CallAudio>,
    media: Option<Media>,
    /// Aufrufer, der auf die Annahme wartet.
    answering: Option<Reply>,
    /// Selbst beendet bzw. abgebrochen.
    hung_up: bool,
    deadline: Option<Instant>,
}

struct Session<'a> {
    account: &'a Account,
    audio: &'a Arc<dyn Audio>,
    publish: &'a Publisher,
    server: SocketAddr,
    local_ip: IpAddr,
    link: Link,
    endpoint: Arc<Endpoint>,
    cancel: CancellationToken,
    layer: Arc<DialogLayer>,
    incoming: TransactionReceiver,
    states: DialogStateReceiver,
    states_tx: DialogStateSender,
    events: mpsc::UnboundedReceiver<Event>,
    events_tx: mpsc::UnboundedSender<Event>,
    registration: Arc<tokio::sync::Mutex<SipRegistration>>,
    contact: HostWithPort,
    call: Option<Call>,
    was_online: bool,
    tone_until: Option<Instant>,
}

fn target(server: SocketAddr, transport: &Transport) -> SipAddr {
    let mut a = SipAddr::from(server);
    a.r#type = Some(transport.sip());
    a
}

/// Offene Verbindung zum Server.
struct Link {
    connection: SipConnection,
    /// Eigene Adresse dieser Verbindung.
    contact: HostWithPort,
    /// Wird ausgelöst, wenn die Verbindung (TCP, TLS) abreißt.
    lost: CancellationToken,
}

impl Link {
    async fn open(
        account: &Account,
        server: SocketAddr,
        local_ip: IpAddr,
        lost: CancellationToken,
    ) -> Result<Link, String> {
        let unreachable = || UNREACHABLE.to_owned();
        let failed = |_| "Die Verbindung zum SIP-Server lässt sich nicht öffnen.".to_owned();
        let tcp = async || {
            let s = tokio::time::timeout(CONNECT_LIMIT, TcpStream::connect(server))
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or_else(unreachable)?;
            let _ = s.set_nodelay(true);
            Ok::<_, String>(s)
        };
        let connection = match &account.transport {
            // Zufälliger Port: weniger Ziel für SIP-Scanner als 5060.
            Transport::Udp => UdpConnection::create_connection(
                SocketAddr::new(local_ip, 0),
                None,
                Some(lost.clone()),
            )
            .await
            .map_err(failed)?
            .into(),
            Transport::Tcp => {
                let s = tcp().await?;
                let mut own = SipAddr::from(s.local_addr().map_err(|_| unreachable())?);
                own.r#type = Some(SipTransport::Tcp);
                SipConnection::Tcp(
                    TcpConnection::from_stream(s, own, Some(lost.clone())).map_err(failed)?,
                )
            }
            Transport::Tls(config) => {
                let host = account.server.trim_matches(['[', ']']).to_owned();
                let name = ServerName::try_from(host)
                    .map_err(|_| "Der Name des SIP-Servers ist ungültig.".to_owned())?;
                let connector = tokio_rustls::TlsConnector::from(Arc::clone(config));
                let s = tcp().await?;
                let s = tokio::time::timeout(CONNECT_LIMIT, connector.connect(name, s))
                    .await
                    .map_err(|_| TLS_FAILED.to_owned())?
                    .map_err(|e| tls_error(&e).to_owned())?;
                SipConnection::Tls(
                    TlsConnection::from_client_stream(
                        s,
                        target(server, &account.transport),
                        Some(lost.clone()),
                    )
                    .await
                    .map_err(failed)?,
                )
            }
        };
        Ok(Link {
            contact: connection.get_addr().addr.clone(),
            connection,
            lost,
        })
    }

    /// Hält NAT-Zuordnung bzw. Verbindung offen (RFC 5626). Nebenher, damit
    /// ein stockender Server das Telefon nicht anhält.
    fn keepalive(&self, server: SocketAddr) {
        const PING: &[u8] = b"\r\n\r\n";
        let connection = self.connection.clone();
        tokio::spawn(async move {
            let _ = match &connection {
                SipConnection::Udp(c) => c.send_raw(PING, &target(server, &Transport::Udp)).await,
                SipConnection::Tcp(c) => c.send_raw(PING).await,
                SipConnection::Tls(c) => c.send_raw(PING).await,
                _ => Ok(()),
            };
        });
    }
}

const UNREACHABLE: &str = "Der SIP-Server ist nicht erreichbar.";
const TLS_FAILED: &str = "Der SIP-Server baut keine verschlüsselte Verbindung (TLS) auf. Bitte Port und Verbindungsart prüfen.";

fn tls_error(e: &std::io::Error) -> &'static str {
    match e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
        Some(rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented) => {
            "Das Zertifikat des SIP-Servers ist ungültig oder gilt nicht für diesen Servernamen."
        }
        _ => TLS_FAILED,
    }
}

/// Adresse, mit der dieses Gerät den Server erreicht.
async fn local_ip(server: SocketAddr) -> std::io::Result<IpAddr> {
    let any: SocketAddr = if server.is_ipv4() {
        ([0, 0, 0, 0], 0).into()
    } else {
        ([0u16; 8], 0).into()
    };
    let s = UdpSocket::bind(any).await?;
    s.connect(server).await?;
    Ok(s.local_addr()?.ip())
}

impl<'a> Session<'a> {
    async fn open(
        account: &'a Account,
        audio: &'a Arc<dyn Audio>,
        publish: &'a Publisher,
    ) -> Result<Session<'a>, String> {
        let lookup = tokio::net::lookup_host((account.server.as_str(), account.port));
        let addrs: Vec<SocketAddr> = tokio::time::timeout(Duration::from_secs(10), lookup)
            .await
            .ok()
            .and_then(Result::ok)
            .map(|a| a.take(16).collect())
            .unwrap_or_default();
        let cancel = CancellationToken::new();
        // IPv4 zuerst: Viele Anbieter vermitteln Ton nur darüber.
        let mut open = None;
        let mut reason = UNREACHABLE.to_owned();
        let order = addrs.iter().filter(|a| a.is_ipv4());
        let order = order.chain(addrs.iter().filter(|a| !a.is_ipv4()));
        for a in order.take(4) {
            let Ok(ip) = local_ip(*a).await else { continue };
            match Link::open(account, *a, ip, cancel.child_token()).await {
                Ok(l) => {
                    open = Some((*a, ip, l));
                    break;
                }
                // Ein falsches Zertifikat sagt mehr als eine weitere Adresse,
                // die nicht antwortet.
                Err(e) if e != UNREACHABLE => reason = e,
                Err(_) => {}
            }
        }
        let (server, local_ip, link) = open.ok_or(reason)?;
        let allowed: Arc<HashSet<IpAddr>> =
            Arc::new(addrs.iter().map(|a| a.ip().to_canonical()).collect());

        let failed = |_| "Die Verbindung zum SIP-Server lässt sich nicht öffnen.".to_owned();
        let transport = TransportLayer::new(cancel.clone());
        transport.set_whitelist(move |ip: IpAddr| {
            let ok = allowed.contains(&ip.to_canonical());
            async move { ok }
        });
        match &link.connection {
            c @ SipConnection::Udp(_) => transport.add_transport(c.clone()),
            c => transport.add_connection(c.clone()),
        }
        let target = target(server, &account.transport);
        let endpoint = Arc::new(
            EndpointBuilder::new()
                .with_user_agent(USER_AGENT)
                .with_transport_layer(transport)
                .with_cancel_token(cancel.clone())
                .with_target_locator(Box::new(ToServer(target)))
                .build(),
        );
        let incoming = endpoint.incoming_transactions().map_err(failed)?;
        let serving = Arc::clone(&endpoint);
        tokio::spawn(async move { serving.serve().await });
        let layer = Arc::new(DialogLayer::new(endpoint.inner.clone()));
        let (states_tx, states) = layer.new_dialog_state_channel();
        let (events_tx, events) = mpsc::unbounded_channel();
        let registration = registration(&endpoint, account, server, &link.contact);
        let s = Session {
            account,
            audio,
            publish,
            server,
            local_ip,
            contact: link.contact.clone(),
            link,
            endpoint,
            cancel,
            layer,
            incoming,
            states,
            states_tx,
            events,
            events_tx,
            registration,
            call: None,
            was_online: false,
            tone_until: None,
        };
        Ok(s)
    }

    fn uri(&self, user: &str) -> Uri {
        uri(self.account, user)
    }

    fn contact_uri(&self) -> Uri {
        contact_uri(self.account, &self.contact)
    }

    /// Baut die abgerissene Verbindung während eines Gesprächs neu auf, damit
    /// Auflegen und Halten weiter ankommen. Der Ton läuft getrennt davon.
    fn relink(&self) {
        let (account, server, ip) = (self.account.clone(), self.server, self.local_ip);
        let (cancel, tx) = (self.cancel.clone(), self.events_tx.clone());
        let work = async move {
            loop {
                let lost = cancel.child_token();
                if let Ok(l) = Link::open(&account, server, ip, lost).await {
                    let _ = tx.send(Event::Linked(l));
                    return;
                }
                tokio::time::sleep(RELINK).await;
            }
        };
        let cancel = self.cancel.clone();
        tokio::spawn(async move { cancel.run_until_cancelled(work).await });
    }

    fn linked(&mut self, l: Link) {
        let layer = &self.endpoint.inner.transport_layer;
        layer.add_connection(l.connection.clone());
        self.contact = l.contact.clone();
        self.registration = registration(&self.endpoint, self.account, self.server, &l.contact);
        self.link = l;
    }

    /// Meldet an bzw. verlängert, ohne auf die Antwort zu warten.
    fn register(&self) {
        let reg = Arc::clone(&self.registration);
        let tx = self.events_tx.clone();
        let registrar = registrar(self.account);
        tokio::spawn(async move {
            let mut reg = reg.lock().await;
            let r = reg.register(registrar, Some(EXPIRES)).await;
            let result = match r {
                Ok(resp) if resp.status_code == StatusCode::OK => Ok(reg.expires()),
                Ok(resp) => Err(match resp.status_code.code() {
                    401 | 403 | 407 => Failure {
                        rejected: true,
                        reason: "Der Anbieter lehnt die Anmeldung ab. Bitte Benutzername und Passwort prüfen.".into(),
                    },
                    404 => Failure {
                        rejected: true,
                        reason: "Der Anbieter kennt diesen Benutzernamen nicht.".into(),
                    },
                    408 => Failure {
                        rejected: false,
                        reason: "Der SIP-Server antwortet nicht.".into(),
                    },
                    c => Failure {
                        rejected: false,
                        reason: format!("Der SIP-Server meldet Fehler {c}."),
                    },
                }),
                Err(_) => Err(Failure {
                    rejected: false,
                    reason: "Der SIP-Server antwortet nicht.".into(),
                }),
            };
            let contact = reg.discovered_public_address();
            let _ = tx.send(Event::Registered { result, contact });
        });
    }

    async fn run(&mut self, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> End {
        self.register();
        // Die Bibliothek wartet 32 s auf Antwort; das ist die obere Grenze.
        let mut renew: Option<Instant> = None;
        let mut keepalive = tokio::time::interval(KEEPALIVE);
        let mut net = tokio::time::interval(NET_CHECK);
        net.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_check = SystemTime::now();
        // Nach einer Störung erst neu aufbauen, wenn kein Gespräch läuft.
        let mut restart: Option<Option<Duration>> = None;
        // Abgerissene Verbindung: bis dahin auf eine Antwort warten.
        let mut dropped: Option<Instant> = None;
        loop {
            if self.call.is_none()
                && let Some(r) = restart
            {
                return End::Restart(r);
            }
            let next = [
                renew,
                dropped,
                self.tone_until,
                self.call.as_ref().and_then(|c| c.deadline),
            ]
            .into_iter()
            .flatten()
            .min();
            let timer = async {
                match next {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                c = rx.recv() => match c {
                    None => return End::Stop(None),
                    Some(Cmd::Stop(done)) => {
                        self.hang_up().await;
                        self.unregister().await;
                        return End::Stop(Some(done));
                    }
                    Some(Cmd::Retry) => {
                        if renew.is_none() {
                            self.publish.registration(Registration::Connecting);
                            // Sonst läuft schon ein Versuch.
                            if restart.is_some() { self.register(); }
                        }
                    }
                    Some(c) => self.command(c).await,
                },
                Some(tx) = self.incoming.recv() => self.request(tx).await,
                Some(s) = self.states.recv() => self.dialog_state(s).await,
                () = self.link.lost.cancelled() => {
                    self.link.lost = CancellationToken::new();
                    dropped = Some(Instant::now() + DROP_GRACE);
                }
                Some(e) = self.events.recv() => match e {
                    Event::Linked(l) => {
                        self.linked(l);
                        // Nach einer Ablehnung nicht erneut versuchen.
                        if restart != Some(None) {
                            self.register();
                        }
                    }
                    Event::Registered { result, contact } => {
                        if let Some(c) = contact {
                            self.contact = c;
                        }
                        match result {
                            Ok(expires) => {
                                self.was_online = true;
                                restart = None;
                                let secs = (expires.clamp(30, 3600) * 3 / 4).clamp(20, RENEW_LIMIT);
                                renew = Some(Instant::now() + Duration::from_secs(u64::from(secs)));
                                self.publish.registration(Registration::Online);
                            }
                            Err(f) => {
                                renew = None;
                                restart = Some((!f.rejected).then_some(Duration::from_secs(2)));
                                self.publish.registration(Registration::Failed {
                                    rejected: f.rejected,
                                    reason: f.reason,
                                });
                            }
                        }
                    }
                    e => self.event(e).await,
                },
                _ = keepalive.tick() => {
                    self.link.keepalive(self.server);
                }
                _ = net.tick() => {
                    // Netzwechsel oder Ruhezustand: Anmeldung gilt nicht mehr.
                    let slept = last_check.elapsed().unwrap_or_default() > NET_CHECK * 3;
                    last_check = SystemTime::now();
                    let moved = local_ip(self.server).await.ok() != Some(self.local_ip);
                    if (slept || moved) && restart.is_none() {
                        self.publish.registration(Registration::Connecting);
                        restart = Some(Some(Duration::ZERO));
                    }
                }
                () = timer => {
                    let t = Instant::now();
                    if dropped.is_some_and(|d| d <= t) {
                        dropped = None;
                        renew = None;
                        if restart.is_none() {
                            restart = Some(Some(Duration::from_secs(2)));
                            self.publish.registration(Registration::Failed {
                                rejected: false,
                                reason: "Die Verbindung zum SIP-Server ist abgerissen.".into(),
                            });
                        }
                        if self.call.is_some() {
                            self.relink();
                        }
                    }
                    if renew.is_some_and(|r| r <= t) {
                        renew = None;
                        self.register();
                    }
                    if self.tone_until.is_some_and(|r| r <= t) {
                        self.tone_until = None;
                        self.audio.tone(None);
                    }
                    if self.call.as_ref().and_then(|c| c.deadline).is_some_and(|d| d <= t) {
                        self.hang_up().await;
                    }
                }
            }
        }
    }

    async fn unregister(&self) {
        let work = async {
            let mut r = self.registration.lock().await;
            let _ = r.register(registrar(self.account), Some(0)).await;
        };
        if self.was_online {
            let _ = tokio::time::timeout(Duration::from_secs(2), work).await;
        }
    }

    async fn close(mut self) {
        if self.call.is_some() {
            self.hang_up().await;
        }
        self.audio.tone(None);
        self.audio.close();
        // Laufende BYE/CANCEL noch hinauslassen.
        tokio::time::sleep(Duration::from_millis(200)).await;
        self.endpoint.shutdown();
        self.cancel.cancel();
    }

    // -------------------------------------------------------- Gespräch

    fn update(&self) {
        let info = self.call.as_ref().map(|c| c.info.clone());
        self.publish.set(|s| s.call = info);
    }

    /// Beendet den Anruf in der Anzeige und meldet ihn für die Liste.
    fn finish(&mut self, outcome: Outcome) {
        let Some(mut c) = self.call.take() else {
            return;
        };
        self.audio.close();
        let id = c.dialog.id();
        self.layer.remove_dialog(&id);
        if let Some(r) = c.answering.take() {
            let _ = r.send(Err("Der Anruf ist beendet.".into()));
        }
        let failed = !c.info.incoming
            && !c.hung_up
            && matches!(
                outcome,
                Outcome::Busy | Outcome::NoAnswer | Outcome::NotFound | Outcome::Failed
            );
        self.audio.tone(failed.then_some(Tone::Busy));
        self.tone_until = failed.then(|| Instant::now() + BUSY_TONE);
        self.update();
        self.publish.observer.ended(&CallRecord {
            id: c.info.id,
            incoming: c.info.incoming,
            number: c.info.number,
            remote_name: c.info.remote_name,
            at: c.at,
            seconds: c.info.since.map_or(0, |s| (now() - s).max(0) as u32),
            outcome,
        });
    }

    async fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Dial(number, secure, reply) => {
                let _ = reply.send(self.dial(&number, secure).await);
            }
            Cmd::Answer(id, reply) => match &mut self.call {
                Some(c) if c.info.id == id && c.info.phase == Phase::Incoming => {
                    c.info.phase = Phase::Answering;
                    c.answering = Some(reply);
                    self.audio.tone(None);
                    self.open_audio(id);
                    self.update();
                }
                _ => {
                    let _ = reply.send(Err("Der Anruf ist nicht mehr da.".into()));
                }
            },
            Cmd::Hangup(id) => {
                if self.call.as_ref().is_some_and(|c| c.info.id == id) {
                    self.hang_up().await;
                }
            }
            Cmd::Mute(id, on) => {
                if let Some(c) = self.call.as_mut().filter(|c| c.info.id == id) {
                    c.info.muted = on;
                    if let Some(m) = &c.media {
                        m.update(|x| x.muted = on);
                    }
                    self.update();
                }
            }
            Cmd::Secure(id, f) => {
                if let Some(c) = self.call.as_mut().filter(|c| c.info.id == id) {
                    match &c.media {
                        Some(m) => m.secure(f),
                        None => f(&mut c.e2e),
                    }
                }
            }
            Cmd::Key(id, key, reply) => {
                let call = self
                    .call
                    .as_ref()
                    .filter(|c| c.info.id == id && c.info.phase == Phase::Active);
                let _ = reply.send(match call {
                    // Die Übertragung verwirft sie ohnehin.
                    Some(c) if c.info.e2e.held() => {
                        Err("Tasten sind gesperrt: Der Anbieter könnte sie mitlesen.".into())
                    }
                    Some(c) if c.media.as_ref().is_some_and(|m| m.key(key)) => Ok(()),
                    _ => Err("Die Gegenstelle nimmt keine Tasten an.".into()),
                });
            }
            Cmd::Retry | Cmd::Stop(_) => {}
        }
    }

    fn open_audio(&self, id: u64) {
        let (audio, tx) = (Arc::clone(self.audio), self.events_tx.clone());
        tokio::task::spawn_blocking(move || {
            let r = audio.open();
            if let Err(mpsc::error::SendError(_)) = tx.send(Event::AudioReady(id, r)) {
                audio.close();
            }
        });
    }

    /// Eigener Schlüssel für ein neues Gespräch, falls verlangt.
    fn key(&self) -> Result<Option<Key>, ()> {
        if !self.account.srtp {
            return Ok(None);
        }
        Key::random().map(Some).ok_or(())
    }

    async fn bind_media(&self) -> std::io::Result<(Arc<UdpSocket>, SocketAddr)> {
        let s = UdpSocket::bind(SocketAddr::new(self.local_ip, 0)).await?;
        let a = s.local_addr()?;
        Ok((Arc::new(s), a))
    }

    async fn dial(&mut self, number: &str, secure: bool) -> Result<(), String> {
        if self.call.is_some() {
            return Err("Es läuft bereits ein Gespräch.".into());
        }
        if self.publish.state.borrow().registration != Registration::Online {
            return Err("Das Telefon ist nicht angemeldet.".into());
        }
        if number.is_empty()
            || number.len() > 40
            || !number
                .chars()
                .all(|c| c.is_ascii_digit() || "+*#".contains(c))
        {
            return Err("Die Rufnummer ist ungültig.".into());
        }
        self.tone_until = None;
        self.audio.tone(None);
        // Erst das Mikrofon, dann wählen: Ohne Ton soll niemand abheben.
        let sound = Arc::clone(self.audio);
        let audio = tokio::task::spawn_blocking(move || sound.open())
            .await
            .unwrap_or_else(|_| Err("Die Tongeräte lassen sich nicht öffnen.".into()))?;
        let mut e2e = Secure::new();
        if secure {
            e2e.rule(Rule::Required);
        }
        let r = self.invite(number, e2e, audio).await;
        if r.is_err() {
            self.audio.close();
        }
        r
    }

    async fn invite(&mut self, number: &str, e2e: Secure, audio: CallAudio) -> Result<(), String> {
        let failed = "Der Anruf lässt sich nicht aufbauen.";
        let (socket, local) = self.bind_media().await.map_err(|_| failed.to_owned())?;
        let key = self.key().map_err(|()| failed.to_owned())?;
        let session = random_u64();
        let me = self.uri(&self.account.username);
        let route_set = self.registration.lock().await.preloaded_route_set();
        let opt = InviteOption {
            caller_display_name: self.account.display_name.clone(),
            caller: me,
            callee: self.uri(number),
            content_type: Some("application/sdp".into()),
            offer: Some(sdp::build(local, session, 1, None, key.as_ref())),
            contact: self.contact_uri(),
            credential: Some(credential(self.account)),
            // Auch mit `Service-Route` nur zum eingestellten Server.
            destination: Some(target(self.server, &self.account.transport)),
            route_set,
            ..Default::default()
        };
        let (dialog, invite) = self
            .layer
            .do_invite_future(opt, self.states_tx.clone())
            .map_err(|_| failed.to_owned())?;
        let id = random_u64();
        let tx = self.events_tx.clone();
        tokio::spawn(async move {
            let r = match invite.await {
                Ok((_, Some(resp))) => Ok((resp.status_code.code(), resp.body)),
                _ => Err(()),
            };
            let _ = tx.send(Event::Invited(id, r));
        });
        self.call = Some(Call {
            info: CallInfo {
                id,
                incoming: false,
                number: number.to_owned(),
                remote_name: None,
                phase: Phase::Dialing,
                since: None,
                muted: false,
                encrypted: self.account.srtp,
                e2e: E2e::Off,
            },
            at: now(),
            call_id: dialog.id().call_id,
            dialog,
            socket,
            local,
            session,
            version: 1,
            key,
            remote: None,
            e2e,
            audio: Some(audio),
            media: None,
            answering: None,
            hung_up: false,
            deadline: Some(Instant::now() + RING_LIMIT),
        });
        self.update();
        Ok(())
    }

    /// Auflegen, abbrechen oder ablehnen, je nach Stand.
    async fn hang_up(&mut self) {
        let Some(c) = &mut self.call else { return };
        let dialog = c.dialog.clone();
        let timed_out = c.deadline.is_some_and(|d| d <= Instant::now());
        c.hung_up = true;
        let outcome = match c.info.phase {
            Phase::Incoming | Phase::Answering => {
                // 486 statt 603: Mailbox und weitere Geräte bleiben möglich.
                let _ = dialog.reject(Some(StatusCode::BusyHere), None);
                if timed_out {
                    Outcome::Missed
                } else {
                    Outcome::Declined
                }
            }
            p => {
                tokio::spawn(async move { dialog.hangup().await });
                match p {
                    Phase::Active | Phase::Held => Outcome::Answered,
                    _ if timed_out => Outcome::NoAnswer,
                    _ => Outcome::Cancelled,
                }
            }
        };
        self.finish(outcome);
    }

    /// Startet die Übertragung, sobald Gegenüber und Tongeräte feststehen.
    fn start_media(&mut self) {
        let (tx, state) = (self.events_tx.clone(), self.events_tx.clone());
        let Some(c) = &mut self.call else { return };
        let live = c.info.since.is_some();
        let (Some(remote), Some(audio)) = (c.remote, &c.audio) else {
            return;
        };
        let muted = c.info.muted;
        match &c.media {
            Some(m) => m.update(|x| {
                x.remote = remote;
                x.live = live;
            }),
            None => {
                let id = c.info.id;
                let control = Control {
                    remote,
                    live,
                    muted,
                };
                c.media = Some(Media::start(
                    Arc::clone(&c.socket),
                    control,
                    c.key,
                    std::mem::take(&mut c.e2e),
                    audio.clone(),
                    move |s| {
                        let _ = state.send(Event::Secured(id, s));
                    },
                    move || {
                        let _ = tx.send(Event::MediaLost(id));
                    },
                ));
            }
        }
    }

    fn connected(&mut self) {
        if let Some(c) = &mut self.call {
            c.info.since.get_or_insert_with(now);
            c.info.phase = Phase::Active;
            c.deadline = None;
        }
        self.start_media();
        self.update();
    }

    async fn event(&mut self, e: Event) {
        match e {
            Event::Registered { .. } | Event::Linked(_) => {}
            Event::Invited(id, r) => {
                let Some(c) = self.call.as_mut().filter(|c| c.info.id == id) else {
                    return;
                };
                match r {
                    Ok((200..=299, body)) => {
                        // Ohne eigene Beschreibung gilt die aus der Klingelphase.
                        if !body.is_empty() {
                            c.remote = sdp::parse(&body, c.key.is_some());
                        }
                        self.audio.tone(None);
                        if c.remote.is_none() {
                            let d = c.dialog.clone();
                            tokio::spawn(async move { d.hangup().await });
                            self.finish(Outcome::Failed);
                        } else {
                            self.connected();
                        }
                    }
                    Ok((code, _)) => self.finish(match code {
                        486 | 600 => Outcome::Busy,
                        603 => Outcome::Declined,
                        404 | 410 | 484 | 604 => Outcome::NotFound,
                        408 | 480 | 487 => Outcome::NoAnswer,
                        _ => Outcome::Failed,
                    }),
                    Err(()) => self.finish(Outcome::Failed),
                }
            }
            Event::AudioReady(id, r) => {
                let Some(c) = self.call.as_mut().filter(|c| c.info.id == id) else {
                    // Anruf inzwischen beendet: Mikrofon wieder schließen,
                    // außer ein neuer Anruf hat es schon geöffnet.
                    if self.call.is_none() {
                        self.audio.close();
                    }
                    return;
                };
                let audio = match r {
                    Ok(a) => a,
                    Err(e) => {
                        // Weiter klingeln, damit nach dem Beheben
                        // angenommen werden kann.
                        c.info.phase = Phase::Incoming;
                        if let Some(r) = c.answering.take() {
                            let _ = r.send(Err(e));
                        }
                        self.audio.tone(Some(Tone::Ring));
                        self.update();
                        return;
                    }
                };
                c.audio = Some(audio);
                let body = sdp::build(
                    c.local,
                    c.session,
                    c.version,
                    c.remote.as_ref(),
                    c.key.as_ref(),
                );
                let headers = vec![Header::ContentType("application/sdp".into())];
                let ok = c.dialog.accept(Some(headers), Some(body)).is_ok();
                if let Some(r) = c.answering.take() {
                    let _ = r.send(if ok {
                        Ok(())
                    } else {
                        Err("Der Anruf lässt sich nicht annehmen.".into())
                    });
                }
                if ok {
                    self.connected();
                } else {
                    self.finish(Outcome::Missed);
                }
            }
            Event::Secured(id, s) => {
                if let Some(c) = self.call.as_mut().filter(|c| c.info.id == id) {
                    c.info.e2e = s;
                    self.update();
                }
            }
            Event::MediaLost(id) => {
                if self.call.as_ref().is_some_and(|c| c.info.id == id) {
                    self.hang_up().await;
                }
            }
        }
    }

    // ---------------------------------------------------- Eingehendes

    async fn request(&mut self, mut tx: Transaction) {
        let in_dialog = tx
            .original
            .to_header()
            .ok()
            .and_then(|t| t.tag().ok())
            .flatten()
            .is_some();
        if in_dialog {
            match self.layer.match_dialog(&tx) {
                Some(mut d) => {
                    tokio::spawn(async move { d.handle(&mut tx).await });
                }
                None if tx.original.method == Method::Ack => {}
                None => reply(tx, StatusCode::CallTransactionDoesNotExist),
            }
            return;
        }
        match tx.original.method {
            Method::Invite => self.invited(tx).await,
            Method::Options | Method::Notify => reply(tx, StatusCode::OK),
            Method::Ack | Method::Cancel => {}
            _ => reply(tx, StatusCode::MethodNotAllowed),
        }
    }

    async fn invited(&mut self, tx: Transaction) {
        let call_id = tx
            .original
            .call_id_header()
            .map(|c| c.value().to_owned())
            .unwrap_or_default();
        let (number, remote_name) = caller(&tx.original);
        if let Some(c) = &self.call {
            // Derselbe Anruf auf zweitem Weg ist kein weiterer Anruf.
            if c.call_id == call_id {
                reply(tx, StatusCode::LoopDetected);
                return;
            }
            reply(tx, StatusCode::BusyHere);
            self.publish.observer.ended(&CallRecord {
                id: random_u64(),
                incoming: true,
                number,
                remote_name,
                at: now(),
                seconds: 0,
                outcome: Outcome::Missed,
            });
            return;
        }
        let srtp = self.account.srtp;
        let Some(remote) = sdp::parse(&tx.original.body, srtp) else {
            let plain = srtp && sdp::parse(&tx.original.body, false).is_some();
            reply(tx, StatusCode::NotAcceptableHere);
            // Unverschlüsselt angeboten: ablehnen, aber nicht verschweigen.
            if plain {
                self.publish.observer.ended(&CallRecord {
                    id: random_u64(),
                    incoming: true,
                    number,
                    remote_name,
                    at: now(),
                    seconds: 0,
                    outcome: Outcome::Missed,
                });
            }
            return;
        };
        let (Ok((socket, local)), Ok(key)) = (self.bind_media().await, self.key()) else {
            reply(tx, StatusCode::ServerInternalError);
            return;
        };
        let Ok(dialog) = self.layer.get_or_create_server_invite(
            &tx,
            self.states_tx.clone(),
            Some(credential(self.account)),
            Some(self.contact_uri()),
        ) else {
            reply(tx, StatusCode::ServerInternalError);
            return;
        };
        let mut handler = dialog.clone();
        let mut tx = tx;
        tokio::spawn(async move { handler.handle(&mut tx).await });
        let _ = dialog.ringing(None, None);
        self.tone_until = None;
        self.audio.tone(Some(Tone::Ring));
        // Erst die App weiß, was für diesen Anrufer gilt.
        let mut e2e = Secure::new();
        e2e.rule(Rule::Unknown);
        self.call = Some(Call {
            info: CallInfo {
                id: random_u64(),
                incoming: true,
                number,
                remote_name,
                phase: Phase::Incoming,
                since: None,
                muted: false,
                encrypted: self.account.srtp,
                e2e: E2e::Off,
            },
            at: now(),
            dialog,
            call_id,
            socket,
            local,
            session: random_u64(),
            version: 1,
            key,
            remote: Some(remote),
            e2e,
            audio: None,
            media: None,
            answering: None,
            hung_up: false,
            deadline: Some(Instant::now() + RING_LIMIT),
        });
        self.update();
    }

    fn current(&mut self, id: &DialogId) -> Option<&mut Call> {
        self.call.as_mut().filter(|c| c.call_id == id.call_id)
    }

    async fn dialog_state(&mut self, s: DialogState) {
        match s {
            DialogState::Early(id, resp) => {
                let audio = Arc::clone(self.audio);
                let Some(c) = self.current(&id).filter(|c| !c.info.incoming) else {
                    return;
                };
                if c.info.since.is_some() {
                    return;
                }
                // Mit Beschreibung liefert das Netz den Rufton selbst.
                if let Some(r) = sdp::parse(&resp.body, c.key.is_some()) {
                    c.remote = Some(r);
                }
                let early = c.remote.is_some();
                if resp.status_code != StatusCode::Trying {
                    c.info.phase = Phase::Ringing;
                    audio.tone((!early).then_some(Tone::Ringback));
                }
                self.start_media();
                self.update();
            }
            DialogState::Updated(id, req, handle) => {
                let Some(c) = self.current(&id) else {
                    let _ = handle.reply(StatusCode::CallTransactionDoesNotExist).await;
                    return;
                };
                c.version += 1;
                let body = if req.body.is_empty() {
                    // Auffrischen ohne Angebot: bei INVITE selbst anbieten.
                    (req.method == Method::Invite).then(|| {
                        sdp::build(
                            c.local,
                            c.session,
                            c.version,
                            c.remote.as_ref(),
                            c.key.as_ref(),
                        )
                    })
                } else {
                    let Some(r) = sdp::parse(&req.body, c.key.is_some()) else {
                        let _ = handle.reply(StatusCode::NotAcceptableHere).await;
                        return;
                    };
                    c.remote = Some(r);
                    if c.info.since.is_some() {
                        c.info.phase = if r.receives {
                            Phase::Active
                        } else {
                            Phase::Held
                        };
                    }
                    Some(sdp::build(
                        c.local,
                        c.session,
                        c.version,
                        Some(&r),
                        c.key.as_ref(),
                    ))
                };
                let headers = body
                    .is_some()
                    .then(|| vec![Header::ContentType("application/sdp".into())]);
                let _ = handle.respond(StatusCode::OK, headers, body).await;
                self.start_media();
                self.update();
            }
            DialogState::Info(_, _, h)
            | DialogState::Options(_, _, h)
            | DialogState::Notify(_, _, h) => {
                let _ = h.reply(StatusCode::OK).await;
            }
            // Weiterleiten auf Zuruf der Gegenseite gibt es nicht.
            DialogState::Refer(_, _, h)
            | DialogState::Message(_, _, h)
            | DialogState::Publish(_, _, h) => {
                let _ = h.reply(StatusCode::Decline).await;
            }
            DialogState::Terminated(id, _) => {
                self.layer.remove_dialog(&id);
                let Some(c) = self.current(&id) else { return };
                let outcome = match c.info.phase {
                    Phase::Incoming | Phase::Answering => Outcome::Missed,
                    Phase::Active | Phase::Held => Outcome::Answered,
                    // Das Ergebnis mit Statuscode folgt als `Invited`.
                    Phase::Dialing | Phase::Ringing => return,
                };
                self.finish(outcome);
            }
            DialogState::Calling(_)
            | DialogState::Trying(_)
            | DialogState::WaitAck(..)
            | DialogState::Confirmed(..) => {}
        }
    }
}

fn reply(mut tx: Transaction, code: StatusCode) {
    tokio::spawn(async move {
        if tx.reply(code).await.is_ok() {
            // Bei INVITE auf das ACK warten, sonst endet es sofort.
            while tx.receive().await.is_some() {}
        }
    });
}

fn credential(a: &Account) -> Credential {
    Credential {
        username: a.username.clone(),
        password: a.password.to_string(),
        realm: None,
        auth_username: a.auth_username.clone(),
    }
}

fn registration(
    endpoint: &Endpoint,
    account: &Account,
    server: SocketAddr,
    contact: &HostWithPort,
) -> Arc<tokio::sync::Mutex<SipRegistration>> {
    let mut reg = SipRegistration::new(endpoint.inner.clone(), Some(credential(account)));
    reg.outbound_proxy = Some(server);
    // Über TCP und TLS muss der Anbieter wissen, dass Anrufe hier nicht per
    // UDP ankommen; bei UDP bildet die Bibliothek die Angabe selbst.
    if !matches!(account.transport, Transport::Udp) {
        reg.contact = Some(rsipstack::sip::typed::Contact {
            display_name: None,
            uri: contact_uri(account, contact),
            params: vec![],
        });
    }
    Arc::new(tokio::sync::Mutex::new(reg))
}

fn contact_uri(a: &Account, contact: &HostWithPort) -> Uri {
    Uri {
        scheme: Some(rsipstack::sip::Scheme::Sip),
        auth: Some(Auth {
            user: a.username.clone(),
            password: None,
        }),
        host_with_port: contact.clone(),
        params: a.transport.params(),
        ..Default::default()
    }
}

/// Adresse des Anbieters für die Anmeldung.
fn registrar(a: &Account) -> Uri {
    Uri {
        params: a.transport.params(),
        ..domain(a)
    }
}

fn domain(a: &Account) -> Uri {
    let host = a.domain.as_deref().unwrap_or(&a.server);
    let host = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => Host::IpAddr(ip),
        Err(_) => Host::Domain(host.into()),
    };
    // Standardport und abweichende Domain ohne Portangabe.
    let port = (a.domain.is_none() && a.port != a.transport.default_port()).then(|| a.port.into());
    Uri {
        scheme: Some(rsipstack::sip::Scheme::Sip),
        host_with_port: HostWithPort { host, port },
        ..Default::default()
    }
}

fn uri(a: &Account, user: &str) -> Uri {
    Uri {
        auth: Some(Auth {
            user: user.to_owned(),
            password: None,
        }),
        ..domain(a)
    }
}

/// Rufnummer und Name des Anrufers. Bevorzugt wird die vom Anbieter
/// bestätigte Angabe (`P-Asserted-Identity`), sonst `From`.
fn caller(req: &Request) -> (String, Option<String>) {
    let asserted = req.headers.iter().find_map(|h| match h {
        Header::PAssertedIdentity(p) => Some(p.value().to_owned()),
        _ => None,
    });
    let from = req
        .from_header()
        .map(|f| f.value().to_owned())
        .unwrap_or_default();
    let (mut number, mut name) = identity(asserted.as_deref().unwrap_or(&from));
    if number.is_empty() && asserted.is_some() {
        (number, name) = identity(&from);
    }
    (number, name)
}

/// Zerlegt `"Name" <sip:nummer@host>;tag=…`.
fn identity(value: &str) -> (String, Option<String>) {
    let clean = |s: &str, max: usize| -> String {
        s.chars()
            .filter(|c| !c.is_control() && !is_bidi(*c))
            .take(max)
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let (name, addr) = match value.rsplit_once('<') {
        Some((n, a)) => (n, a.split('>').next().unwrap_or_default()),
        None => ("", value.split(';').next().unwrap_or_default()),
    };
    let addr = addr.trim();
    let user = match addr.strip_prefix("tel:") {
        Some(t) => t.split(';').next().unwrap_or_default().to_owned(),
        None => parse_uri(addr)
            .ok()
            .and_then(|u| u.user().map(str::to_owned))
            .unwrap_or_default(),
    };
    // Parameter im Benutzerteil (`+49…;phone-context=…`) abschneiden.
    let user = clean(user.split(';').next().unwrap_or_default(), 60);
    let hidden = ["anonymous", "unknown", "unavailable", "restricted", ""]
        .contains(&user.to_ascii_lowercase().as_str());
    let name = clean(name.trim().trim_matches('"'), 80);
    let name = (!name.is_empty() && !name.eq_ignore_ascii_case("anonymous") && name != user)
        .then_some(name);
    if hidden {
        (String::new(), None)
    } else {
        (user, name)
    }
}

/// Zeichen, die die Leserichtung umkehren und Anzeigen fälschen können.
fn is_bidi(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anrufer_lesen() {
        let f = |s: &str| identity(s);
        assert_eq!(
            f("\"Erika Muster\" <sip:+4930123456@example.org>;tag=1"),
            ("+4930123456".into(), Some("Erika Muster".into()))
        );
        assert_eq!(
            f("<sip:030123@example.org;user=phone>;tag=1"),
            ("030123".into(), None)
        );
        assert_eq!(f("sip:200@192.0.2.1;tag=9"), ("200".into(), None));
        assert_eq!(
            f("<tel:+4930123;phone-context=x>"),
            ("+4930123".into(), None)
        );
        assert_eq!(
            f("\"Anonymous\" <sip:anonymous@anonymous.invalid>"),
            (String::new(), None)
        );
        assert_eq!(f("kaputt"), (String::new(), None));
        let (_, n) = f("\"Bank\u{202e}\u{7}\" <sip:1@example.org>");
        assert_eq!(n.as_deref(), Some("Bank"));
        assert!(f(&format!("<sip:{}@example.org>", "9".repeat(500))).0.len() <= 60);
    }

    #[test]
    fn adressen() {
        let mut a = Account {
            server: "sip.example.org".into(),
            port: 5060,
            transport: Transport::Udp,
            srtp: false,
            domain: None,
            username: "alice".into(),
            auth_username: None,
            password: Zeroizing::new(String::new()),
            display_name: None,
        };
        assert_eq!(uri(&a, "+4930").to_string(), "sip:+4930@sip.example.org");
        a.port = 5070;
        assert_eq!(uri(&a, "1").to_string(), "sip:1@sip.example.org:5070");
        a.transport = Transport::Tcp;
        a.port = 5060;
        assert_eq!(
            registrar(&a).to_string(),
            "sip:sip.example.org;transport=TCP"
        );
        assert_eq!(uri(&a, "1").to_string(), "sip:1@sip.example.org");
        a.domain = Some("example.org".into());
        assert_eq!(uri(&a, "*62#").host_with_port.to_string(), "example.org");
        // Zeichen aus der Eingabe verändern nie das Ziel.
        assert_eq!(
            parse_uri(&uri(&a, "*62#").to_string())
                .unwrap()
                .host_with_port
                .to_string(),
            "example.org"
        );
    }
}
