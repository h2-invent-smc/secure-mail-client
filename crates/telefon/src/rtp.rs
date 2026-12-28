//! RTP (RFC 3550): Pakete lesen und schreiben, Tonwahl (RFC 4733) und
//! Ausgleich von Laufzeitschwankungen.

use std::collections::BTreeMap;

const HEADER: usize = 12;
/// Größtes angenommenes Tonpaket: 60 ms.
const MAX_PAYLOAD: usize = 480;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub payload_type: u8,
    pub seq: u16,
    pub ssrc: u32,
    pub payload: &'a [u8],
}

/// Liest ein Paket; `None` bei allem, was kein gültiges RTP ist.
pub fn parse(data: &[u8]) -> Option<Packet<'_>> {
    let head = data.get(..HEADER)?;
    if head[0] >> 6 != 2 {
        return None;
    }
    let (padding, extension, csrc) = (head[0] & 0x20 != 0, head[0] & 0x10 != 0, head[0] & 0x0f);
    let mut start = HEADER + usize::from(csrc) * 4;
    if extension {
        let ext = data.get(start..start + 4)?;
        start += 4 + usize::from(u16::from_be_bytes([ext[2], ext[3]])) * 4;
    }
    let mut end = data.len();
    if padding {
        let n = usize::from(*data.last()?);
        if n == 0 {
            return None;
        }
        end = end.checked_sub(n)?;
    }
    let payload = data.get(start..end)?;
    if payload.len() > MAX_PAYLOAD {
        return None;
    }
    Some(Packet {
        payload_type: head[1] & 0x7f,
        seq: u16::from_be_bytes([head[2], head[3]]),
        ssrc: u32::from_be_bytes([head[8], head[9], head[10], head[11]]),
        payload,
    })
}

/// Fortlaufende Zählung der eigenen Pakete.
#[derive(Debug)]
pub struct Sender {
    seq: u16,
    timestamp: u32,
    ssrc: u32,
}

impl Sender {
    /// Startwerte zufällig (RFC 3550 Abschn. 5.1).
    pub fn new() -> Sender {
        let mut r = [0u8; 10];
        // Ohne Zufall nur vorhersagbare Zähler, kein Schutzverlust.
        let _ = getrandom::fill(&mut r);
        Sender {
            // Untere Hälfte: So bleibt der Überlaufzähler von SRTP auch dann
            // eindeutig, wenn die ersten Pakete verloren gehen (RFC 3711).
            seq: u16::from_be_bytes([r[0], r[1]]) >> 1,
            timestamp: u32::from_be_bytes([r[2], r[3], r[4], r[5]]),
            ssrc: u32::from_be_bytes([r[6], r[7], r[8], r[9]]),
        }
    }

    pub fn timestamp(&self) -> u32 {
        self.timestamp
    }

    /// Zeit weiterzählen (je Takt).
    pub fn advance(&mut self, samples: u32) {
        self.timestamp = self.timestamp.wrapping_add(samples);
    }

    pub fn packet(&mut self, pt: u8, marker: bool, timestamp: u32, payload: &[u8]) -> Vec<u8> {
        let mut p = Vec::with_capacity(HEADER + payload.len());
        p.push(0x80);
        p.push((u8::from(marker) << 7) | (pt & 0x7f));
        p.extend_from_slice(&self.seq.to_be_bytes());
        p.extend_from_slice(&timestamp.to_be_bytes());
        p.extend_from_slice(&self.ssrc.to_be_bytes());
        p.extend_from_slice(payload);
        self.seq = self.seq.wrapping_add(1);
        p
    }
}

impl Default for Sender {
    fn default() -> Self {
        Self::new()
    }
}

/// Ereignisnummer einer Taste (RFC 4733).
pub fn dtmf_event(key: char) -> Option<u8> {
    match key {
        '0'..='9' => Some(key as u8 - b'0'),
        '*' => Some(10),
        '#' => Some(11),
        _ => None,
    }
}

/// Nutzlast eines Tastentons: Ereignis, Ende, Lautstärke −10 dBm0, Dauer.
pub fn dtmf_payload(event: u8, end: bool, duration: u16) -> [u8; 4] {
    let d = duration.to_be_bytes();
    [event, (u8::from(end) << 7) | 10, d[0], d[1]]
}

/// Sortiert Pakete und gleicht Schwankungen aus.
#[derive(Debug, Default)]
pub struct Jitter {
    /// Pakete nach fortlaufender (erweiterter) Nummer.
    buf: BTreeMap<i64, Vec<i16>>,
    next: Option<i64>,
    /// Zuletzt gesehene erweiterte Nummer.
    last: Option<i64>,
    ssrc: Option<u32>,
    primed: bool,
    /// Letztes Stück, um Lücken leiser werdend zu überbrücken.
    prev: Vec<i16>,
    lost: u32,
}

/// So viele Pakete puffern, bevor die Wiedergabe beginnt (60 ms).
const PRIME: usize = 3;
/// Darüber wird aufgeholt, damit die Verzögerung nicht wächst.
const LIMIT: usize = 12;

impl Jitter {
    pub fn push(&mut self, seq: u16, ssrc: u32, pcm: Vec<i16>) {
        if self.ssrc != Some(ssrc) {
            *self = Jitter {
                ssrc: Some(ssrc),
                ..Default::default()
            };
        }
        let ext = match self.last {
            None => i64::from(seq),
            // Abstand als i16: Überlauf der 16-Bit-Zählung.
            Some(l) => l + i64::from(seq.wrapping_sub(l as u16) as i16),
        };
        if self.last.is_some_and(|l| (ext - l).abs() > 500) {
            // Sprung in der Zählung: neu beginnen.
            self.buf.clear();
            self.next = None;
            self.primed = false;
        }
        self.last = Some(self.last.map_or(ext, |l| {
            if (ext - l).abs() > 500 {
                ext
            } else {
                l.max(ext)
            }
        }));
        if self.next.is_some_and(|n| ext < n) {
            return; // zu spät
        }
        self.buf.insert(ext, pcm);
        while self.buf.len() > LIMIT {
            self.buf.pop_first();
            self.next = self.buf.first_key_value().map(|(k, _)| *k);
        }
    }

    /// Nächstes Stück für die Wiedergabe; `None`: noch puffern.
    pub fn pop(&mut self) -> Option<Vec<i16>> {
        if !self.primed {
            if self.buf.len() < PRIME {
                return None;
            }
            self.primed = true;
            self.next = self.buf.first_key_value().map(|(k, _)| *k);
        }
        let n = self.next?;
        self.next = Some(n + 1);
        if let Some(p) = self.buf.remove(&n) {
            self.lost = 0;
            self.prev.clone_from(&p);
            return Some(p);
        }
        if self.buf.is_empty() {
            // Nichts mehr da: neu puffern.
            self.primed = false;
            self.next = Some(n);
            return None;
        }
        // Lücke: letztes Stück leiser wiederholen, danach Stille.
        self.lost += 1;
        for s in &mut self.prev {
            *s = if self.lost > 3 { 0 } else { *s / 2 };
        }
        Some(self.prev.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paket_hin_und_zurueck() {
        let mut s = Sender::new();
        let ts = s.timestamp();
        let a = s.packet(8, true, ts, &[1, 2, 3]);
        let b = s.packet(8, false, ts, &[4]);
        let (pa, pb) = (parse(&a).unwrap(), parse(&b).unwrap());
        assert_eq!((pa.payload_type, pa.payload), (8, &[1u8, 2, 3][..]));
        assert_eq!(pb.seq, pa.seq.wrapping_add(1));
        assert_eq!(pa.ssrc, pb.ssrc);
    }

    #[test]
    fn ungueltige_pakete() {
        assert!(parse(&[]).is_none());
        assert!(parse(&[0x80; 11]).is_none());
        assert!(parse(&[0x40; 20]).is_none(), "falsche Version");
        // CSRC, Erweiterung und Füllung über das Paketende hinaus.
        let mut p = [0u8; 16];
        p[0] = 0x8f;
        assert!(parse(&p).is_none());
        p[0] = 0x90;
        p[14] = 0xff;
        assert!(parse(&p).is_none());
        p = [0u8; 16];
        p[0] = 0xa0;
        assert!(parse(&p).is_none(), "Füllung 0");
        p[15] = 200;
        assert!(parse(&p).is_none());
        assert!(parse(&[0x80; HEADER + MAX_PAYLOAD + 1]).is_none());
        // Zufällige Eingaben: kein Absturz.
        let mut buf = [0u8; 64];
        for i in 0..20_000usize {
            getrandom::fill(&mut buf).unwrap();
            buf[0] = (buf[0] & 0x3f) | 0x80;
            let _ = parse(&buf[..i % 65]);
        }
    }

    fn stueck(n: i16) -> Vec<i16> {
        vec![n; 160]
    }

    #[test]
    fn puffer_sortiert_und_ueberbrueckt() {
        let mut j = Jitter::default();
        // Überlauf der Zählung und vertauschte Reihenfolge.
        for (seq, v) in [(65_534u16, 1), (0, 3), (65_535, 2), (2, 5)] {
            j.push(seq, 7, stueck(v * 100));
        }
        let got: Vec<i16> = (0..5).filter_map(|_| j.pop()).map(|p| p[0]).collect();
        assert_eq!(got, [100, 200, 300, 150, 500]);
        assert!(j.pop().is_none(), "leer: neu puffern");
        // Verspätetes Paket wird verworfen.
        j.push(1, 7, stueck(9));
        assert!(j.buf.is_empty());
    }

    #[test]
    fn puffer_waechst_nicht() {
        let mut j = Jitter::default();
        for i in 0..5_000u32 {
            j.push(i as u16, 7, stueck(i as i16));
            assert!(j.buf.len() <= LIMIT);
        }
        // Neue Quelle: von vorn.
        j.push(9, 8, stueck(1));
        assert_eq!(j.buf.len(), 1);
        // Großer Sprung: neu beginnen, kein Hängen.
        for s in [30_000u16, 30_001, 30_002] {
            j.push(s, 8, stueck(5));
        }
        assert_eq!(j.pop().unwrap()[0], 5);
    }

    #[test]
    fn tastentoene() {
        assert_eq!(dtmf_event('7'), Some(7));
        assert_eq!((dtmf_event('*'), dtmf_event('#')), (Some(10), Some(11)));
        assert_eq!(dtmf_event('A'), None);
        assert_eq!(dtmf_payload(5, true, 800), [5, 0x8a, 3, 0x20]);
    }
}
