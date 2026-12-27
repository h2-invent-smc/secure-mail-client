//! Mikrofon, Lautsprecher und Klingelton über die Tonsysteme der
//! Plattformen (`cpal`). Alle Geräte laufen in einem eigenen Thread.
//!
//! Das Mikrofon wird nur für ein Gespräch geöffnet, nie zum Klingeln. Töne
//! erzeugt die App selbst; es gibt keine Tondateien.

use std::f32::consts::TAU;
use std::sync::mpsc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, FromSample, SampleFormat, SizedSample, Stream, StreamConfig, SupportedBufferSize,
    SupportedStreamConfig,
};
use serde::{Deserialize, Serialize};

use crate::codec::RATE;
use crate::media::Queue;

/// Gewählte Geräte; `None`: Standardgerät des Systems.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Devices {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    pub ringer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    /// Kennung des Tonsystems, stabil über Neustarts.
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DeviceList {
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
}

/// Töne außerhalb des Gesprächs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Klingeln bei einem eingehenden Anruf.
    Ring,
    /// Freizeichen: Beim Angerufenen klingelt es.
    Ringback,
    /// Besetzt oder nicht erreichbar.
    Busy,
}

/// Puffer eines Gesprächs.
#[derive(Clone)]
pub struct CallAudio {
    pub mic: Queue,
    pub speaker: Queue,
}

/// Ton für das Telefon; in Tests nachgestellt.
pub trait Audio: Send + Sync + 'static {
    /// Mikrofon und Lautsprecher öffnen (blockiert).
    fn open(&self) -> Result<CallAudio, String>;
    fn close(&self);
    /// Ton abspielen; `None`: Ruhe.
    fn tone(&self, tone: Option<Tone>);
}

enum Cmd {
    Open(mpsc::Sender<Result<CallAudio, String>>),
    Close,
    Tone(Option<Tone>),
    Devices(Devices),
    List(mpsc::Sender<DeviceList>),
    /// Gerät ausgefallen (z. B. Headset abgezogen).
    Broken,
}

/// Tonausgabe und -aufnahme des Systems.
pub struct SystemAudio {
    tx: mpsc::Sender<Cmd>,
}

impl SystemAudio {
    pub fn start(devices: Devices) -> std::io::Result<SystemAudio> {
        let (tx, rx) = mpsc::channel();
        let back = tx.clone();
        std::thread::Builder::new()
            .name("telefon-ton".into())
            .spawn(move || engine(devices, &rx, &back))?;
        Ok(SystemAudio { tx })
    }

    pub fn set_devices(&self, d: Devices) {
        let _ = self.tx.send(Cmd::Devices(d));
    }

    /// Verfügbare Geräte (blockiert).
    pub fn list(&self) -> DeviceList {
        let (tx, rx) = mpsc::channel();
        let _ = self.tx.send(Cmd::List(tx));
        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_default()
    }
}

impl Audio for SystemAudio {
    fn open(&self) -> Result<CallAudio, String> {
        let (tx, rx) = mpsc::channel();
        let _ = self.tx.send(Cmd::Open(tx));
        // Beim ersten Mal fragt macOS nach dem Mikrofonrecht.
        rx.recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| Err("Das Tonsystem antwortet nicht.".into()))
    }

    fn close(&self) {
        let _ = self.tx.send(Cmd::Close);
    }

    fn tone(&self, tone: Option<Tone>) {
        let _ = self.tx.send(Cmd::Tone(tone));
    }
}

/// Ein offenes Gespräch: Puffer und Datenströme.
struct Open {
    audio: CallAudio,
    _streams: Option<(Stream, Stream)>,
}

fn engine(mut devices: Devices, rx: &mpsc::Receiver<Cmd>, back: &mpsc::Sender<Cmd>) {
    let mut call: Option<Open> = None;
    let mut tone: Option<(Tone, Option<Stream>)> = None;
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Open(reply) => {
                call = None;
                let audio = CallAudio {
                    // 100 ms bzw. 400 ms Verzögerung höchstens.
                    mic: Queue::new(RATE as usize / 10),
                    speaker: Queue::new(RATE as usize * 2 / 5),
                };
                let r = open_call(&devices, &audio, back).map(|s| {
                    call = Some(Open {
                        audio: audio.clone(),
                        _streams: Some(s),
                    });
                    audio
                });
                let _ = reply.send(r);
            }
            Cmd::Close => call = None,
            Cmd::Tone(t) => {
                if tone.as_ref().map(|(k, _)| *k) != t {
                    tone = t.map(|t| (t, play(t, &devices, back)));
                }
            }
            Cmd::List(reply) => {
                let _ = reply.send(list());
            }
            Cmd::Devices(d) if d == devices => {}
            c @ (Cmd::Devices(_) | Cmd::Broken) => {
                if let Cmd::Devices(d) = c {
                    devices = d;
                } else {
                    // Meldungen beider Ströme zusammenfassen und dem System
                    // Zeit geben, das neue Standardgerät zu wählen.
                    std::thread::sleep(Duration::from_millis(300));
                }
                if let Some(c) = &mut call {
                    c._streams = None;
                    c._streams = open_call(&devices, &c.audio, back).ok();
                }
                if let Some((t, s)) = &mut tone {
                    *s = None;
                    *s = play(*t, &devices, back);
                }
            }
        }
    }
}

fn open_call(
    d: &Devices,
    audio: &CallAudio,
    back: &mpsc::Sender<Cmd>,
) -> Result<(Stream, Stream), String> {
    // Lautsprecher zuerst: Er weckt das Tonsystem; das Mikrofon wartet auf
    // seine ersten Daten.
    let speaker = audio.speaker.clone();
    let out = output(d.speaker.as_deref(), move || speaker.pop(), back)
        .ok_or("Der Lautsprecher lässt sich nicht öffnen. Bitte die Auswahl prüfen.")?;
    let mic = input(d.microphone.as_deref(), audio.mic.clone(), back).ok_or(
        "Das Mikrofon lässt sich nicht öffnen. Bitte Auswahl und Mikrofonrecht des Systems prüfen.",
    )?;
    Ok((mic, out))
}

fn play(tone: Tone, d: &Devices, back: &mpsc::Sender<Cmd>) -> Option<Stream> {
    let device = match tone {
        Tone::Ring => d.ringer.as_deref(),
        _ => d.speaker.as_deref(),
    };
    let mut n = 0u64;
    let source = move || {
        let s = tone_sample(tone, n);
        n += 1;
        s
    };
    output(device, source, back)
}

/// Wert Nummer `n` eines Tons bei 8 kHz.
fn tone_sample(tone: Tone, n: u64) -> i16 {
    let ms = n * 1000 / u64::from(RATE);
    let sine = |f: f32| {
        // Ganze Sekunden sind bei ganzzahligen Frequenzen eine Periode.
        ((n % u64::from(RATE)) as f32 / RATE as f32 * f * TAU).sin()
    };
    let v = match tone {
        // Zwei Töne im schnellen Wechsel, eine Sekunde an, zwei aus.
        Tone::Ring if ms % 3000 < 1000 => 0.30 * sine(if ms % 100 < 50 { 784.0 } else { 988.0 }),
        // Deutsche Hörtöne: 425 Hz.
        Tone::Ringback if ms % 5000 < 1000 => 0.12 * sine(425.0),
        Tone::Busy if ms % 960 < 480 => 0.12 * sine(425.0),
        _ => 0.0,
    };
    (v * f32::from(i16::MAX)) as i16
}

// ------------------------------------------------------------------ Geräte

/// Unter Linux nennt ALSA Dutzende technischer Namen; nur die brauchbaren.
fn useful(id: &str) -> bool {
    match id.split_once(':') {
        Some(("alsa", pcm)) => ["default", "pipewire", "pulse", "sysdefault", "plughw"]
            .iter()
            .any(|p| pcm.starts_with(p)),
        _ => true,
    }
}

fn describe(d: &cpal::Device) -> Option<DeviceInfo> {
    let id = d.id().ok()?.to_string();
    let name: String = d
        .description()
        .map_or_else(|_| id.clone(), |x| x.name().to_owned())
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    useful(&id).then_some(DeviceInfo { id, name })
}

fn list() -> DeviceList {
    let host = cpal::default_host();
    let collect = |it: Option<Vec<DeviceInfo>>| {
        let mut v: Vec<DeviceInfo> = Vec::new();
        for d in it.unwrap_or_default() {
            if v.len() < 100 && !v.iter().any(|x| x.id == d.id) {
                v.push(d);
            }
        }
        v
    };
    DeviceList {
        inputs: collect(
            host.input_devices()
                .ok()
                .map(|i| i.filter_map(|d| describe(&d)).collect()),
        ),
        outputs: collect(
            host.output_devices()
                .ok()
                .map(|i| i.filter_map(|d| describe(&d)).collect()),
        ),
    }
}

/// Gewähltes Gerät; fehlt es (abgezogen), das Standardgerät.
fn pick(id: Option<&str>, input: bool) -> Option<cpal::Device> {
    let host = cpal::default_host();
    id.and_then(|i| i.parse().ok())
        .and_then(|i| host.device_by_id(&i))
        .filter(|d| {
            if input {
                d.supports_input()
            } else {
                d.supports_output()
            }
        })
        .or_else(|| {
            if input {
                host.default_input_device()
            } else {
                host.default_output_device()
            }
        })
}

/// Unter Linux puffert PulseAudio von sich aus bis zu zwei Sekunden; für ein
/// Gespräch gelten 20 ms. macOS und Windows liefern von Haus aus kurze Stücke.
fn short_buffer(c: &SupportedStreamConfig) -> StreamConfig {
    let mut out = c.config();
    let frames = c.sample_rate() / 50;
    if cfg!(target_os = "linux")
        && let SupportedBufferSize::Range { min, max } = c.buffer_size()
    {
        out.buffer_size = BufferSize::Fixed(frames.clamp(*min, *max));
    }
    out
}

fn on_error(back: &mpsc::Sender<Cmd>) -> impl FnMut(cpal::Error) + Send + 'static {
    let back = back.clone();
    let mut sent = false;
    move |e| {
        use cpal::ErrorKind as K;
        if !sent && matches!(e.kind(), K::DeviceNotAvailable | K::StreamInvalidated) {
            sent = true;
            let _ = back.send(Cmd::Broken);
        }
    }
}

fn input(id: Option<&str>, to: Queue, back: &mpsc::Sender<Cmd>) -> Option<Stream> {
    fn build<T: SizedSample + Send + 'static>(
        d: &cpal::Device,
        c: StreamConfig,
        to: Queue,
        back: &mpsc::Sender<Cmd>,
    ) -> Option<Stream>
    where
        f32: FromSample<T>,
    {
        let channels = usize::from(c.channels).max(1);
        let mut down = Down::new(c.sample_rate);
        let mut out: Vec<i16> = Vec::with_capacity(4096);
        d.build_input_stream(
            c,
            move |data: &[T], _: &_| {
                out.clear();
                for f in data.chunks_exact(channels) {
                    let sum: f32 = f
                        .iter()
                        .map(|s| <f32 as cpal::Sample>::from_sample(*s))
                        .sum();
                    down.push(sum / channels as f32, |s| out.push(s));
                }
                to.push(&out);
            },
            on_error(back),
            None,
        )
        .ok()
    }
    let d = pick(id, true)?;
    let c = d.default_input_config().ok()?;
    let (f, c) = (c.sample_format(), short_buffer(&c));
    let s = match f {
        SampleFormat::F32 => build::<f32>(&d, c, to, back),
        SampleFormat::F64 => build::<f64>(&d, c, to, back),
        SampleFormat::I16 => build::<i16>(&d, c, to, back),
        SampleFormat::U16 => build::<u16>(&d, c, to, back),
        SampleFormat::I32 => build::<i32>(&d, c, to, back),
        SampleFormat::I24 => build::<cpal::I24>(&d, c, to, back),
        SampleFormat::U8 => build::<u8>(&d, c, to, back),
        _ => None,
    }?;
    s.play().ok()?;
    Some(s)
}

fn output(
    id: Option<&str>,
    source: impl FnMut() -> i16 + Send + 'static,
    back: &mpsc::Sender<Cmd>,
) -> Option<Stream> {
    fn build<T: SizedSample + FromSample<f32> + Send + 'static>(
        d: &cpal::Device,
        c: StreamConfig,
        mut source: impl FnMut() -> i16 + Send + 'static,
        back: &mpsc::Sender<Cmd>,
    ) -> Option<Stream> {
        let channels = usize::from(c.channels).max(1);
        let mut up = Up::new(c.sample_rate);
        d.build_output_stream(
            c,
            move |data: &mut [T], _: &_| {
                for f in data.chunks_mut(channels) {
                    f.fill(T::from_sample(up.next(&mut source)));
                }
            },
            on_error(back),
            None,
        )
        .ok()
    }
    let d = pick(id, false)?;
    let c = d.default_output_config().ok()?;
    let (f, c) = (c.sample_format(), short_buffer(&c));
    let s = match f {
        SampleFormat::F32 => build::<f32>(&d, c, source, back),
        SampleFormat::F64 => build::<f64>(&d, c, source, back),
        SampleFormat::I16 => build::<i16>(&d, c, source, back),
        SampleFormat::U16 => build::<u16>(&d, c, source, back),
        SampleFormat::I32 => build::<i32>(&d, c, source, back),
        SampleFormat::I24 => build::<cpal::I24>(&d, c, source, back),
        SampleFormat::U8 => build::<u8>(&d, c, source, back),
        _ => None,
    }?;
    s.play().ok()?;
    Some(s)
}

// ------------------------------------------------------------- Umtastung

/// Tiefpass (gefenstertes Sinc) bei 3,4 kHz gegen Spiegelfrequenzen.
struct LowPass {
    taps: Vec<f32>,
    hist: Vec<f32>,
    pos: usize,
}

impl LowPass {
    fn new(rate: u32) -> LowPass {
        // Etwa 2 ms Fensterlänge, unabhängig von der Rate.
        let n = (rate as usize / 500).clamp(16, 400) | 1;
        let fc = (3_400.0 / rate as f32).min(0.49);
        let mid = (n / 2) as f32;
        let mut taps: Vec<f32> = (0..n)
            .map(|i| {
                let x = i as f32 - mid;
                let sinc = if x == 0.0 {
                    2.0 * fc
                } else {
                    (TAU * fc * x).sin() / (std::f32::consts::PI * x)
                };
                sinc * (0.54 - 0.46 * (TAU * i as f32 / (n - 1) as f32).cos())
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        LowPass {
            hist: vec![0.0; n],
            taps,
            pos: 0,
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let n = self.hist.len();
        self.hist[self.pos] = x;
        self.pos = (self.pos + 1) % n;
        let (new, old) = self.hist.split_at(self.pos);
        old.iter()
            .chain(new)
            .zip(&self.taps)
            .map(|(h, t)| h * t)
            .sum()
    }
}

fn to_i16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

/// Geräterate → 8 kHz.
struct Down {
    filter: LowPass,
    step: f64,
    pos: f64,
    prev: f32,
}

impl Down {
    fn new(rate: u32) -> Down {
        Down {
            filter: LowPass::new(rate),
            step: f64::from(rate.max(1)) / f64::from(RATE),
            pos: 0.0,
            prev: 0.0,
        }
    }

    fn push(&mut self, x: f32, mut out: impl FnMut(i16)) {
        let y = self.filter.run(x);
        // `pos`: Abstand des nächsten Ausgabewerts vom vorigen Eingabewert.
        while self.pos < 1.0 {
            out(to_i16(self.prev + (y - self.prev) * self.pos as f32));
            self.pos += self.step;
        }
        self.pos -= 1.0;
        self.prev = y;
    }
}

/// 8 kHz → Geräterate.
struct Up {
    filter: LowPass,
    step: f64,
    pos: f64,
    a: f32,
    b: f32,
}

impl Up {
    fn new(rate: u32) -> Up {
        Up {
            filter: LowPass::new(rate),
            step: f64::from(RATE) / f64::from(rate.max(1)),
            pos: 1.0,
            a: 0.0,
            b: 0.0,
        }
    }

    fn next(&mut self, source: &mut impl FnMut() -> i16) -> f32 {
        while self.pos >= 1.0 {
            self.a = self.b;
            self.b = f32::from(source()) / 32_768.0;
            self.pos -= 1.0;
        }
        let v = self.a + (self.b - self.a) * self.pos as f32;
        self.pos += self.step;
        self.filter.run(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
    }

    fn down(rate: u32, f: f32) -> Vec<f32> {
        let mut d = Down::new(rate);
        let mut out = Vec::new();
        for i in 0..rate {
            let x = (i as f32 / rate as f32 * f * TAU).sin() * 0.5;
            d.push(x, |s| out.push(f32::from(s) / 32_768.0));
        }
        out
    }

    #[test]
    fn umtastung() {
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let v = down(rate, 1_000.0);
            assert!((v.len() as i64 - 8_000).abs() <= 1, "{rate}: {}", v.len());
            assert!((rms(&v[500..]) - 0.354).abs() < 0.03, "{rate}");
            // Oberhalb von 4 kHz: gedämpft statt gespiegelt.
            assert!(rms(&down(rate, 6_000.0)[500..]) < 0.02, "{rate}");
            let mut up = Up::new(rate);
            let (mut n, mut used) = (0u32, 0u32);
            let v: Vec<f32> = (0..rate)
                .map(|_| {
                    up.next(&mut || {
                        used += 1;
                        n += 1;
                        ((n as f32 / 8.0 * TAU).sin() * 16_000.0) as i16
                    })
                })
                .collect();
            assert!((i64::from(used) - 8_000).abs() <= 2, "{rate}: {used}");
            assert!(
                (rms(&v[2_000..]) - 0.33).abs() < 0.05,
                "{rate}: {}",
                rms(&v[2_000..])
            );
        }
    }

    #[test]
    fn toene() {
        let loud = |t, from: u64| (from..from + 400).any(|n| tone_sample(t, n) != 0);
        assert!(loud(Tone::Ring, 0) && !loud(Tone::Ring, 12_000));
        assert!(loud(Tone::Ringback, 0) && !loud(Tone::Ringback, 12_000));
        assert!(loud(Tone::Busy, 0) && !loud(Tone::Busy, 4_000));
    }

    #[test]
    fn geraeteauswahl() {
        assert!(useful("alsa:default") && useful("alsa:plughw:CARD=PCH,DEV=0"));
        assert!(!useful("alsa:surround51:CARD=PCH") && !useful("alsa:null"));
        assert!(useful("pulseaudio:alsa_output.usb"));
        // Ohne Tonhardware (CI): Fehlermeldung statt Absturz.
        let a = SystemAudio::start(Devices {
            microphone: Some("gibt:es:nicht".into()),
            ..Default::default()
        })
        .unwrap();
        let _ = a.list();
        a.tone(Some(Tone::Ring));
        a.tone(None);
        let _ = a.open();
        a.close();
    }
}
