//! G.711 (ITU-T): A-law (PCMA) und µ-law (PCMU), 8 kHz, ein Kanal.

/// Abtastrate von G.711.
pub const RATE: u32 = 8000;
/// Werte je Paket bei 20 ms.
pub const FRAME: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Pcma,
    Pcmu,
}

impl Codec {
    /// Feste RTP-Nutzlastnummer (RFC 3551).
    pub fn payload_type(self) -> u8 {
        match self {
            Codec::Pcmu => 0,
            Codec::Pcma => 8,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Codec::Pcmu => "PCMU",
            Codec::Pcma => "PCMA",
        }
    }

    pub fn encode(self, pcm: &[i16]) -> Vec<u8> {
        pcm.iter()
            .map(|s| match self {
                Codec::Pcmu => encode_ulaw(*s),
                Codec::Pcma => encode_alaw(*s),
            })
            .collect()
    }

    pub fn decode(self, data: &[u8]) -> Vec<i16> {
        data.iter()
            .map(|b| match self {
                Codec::Pcmu => decode_ulaw(*b),
                Codec::Pcma => decode_alaw(*b),
            })
            .collect()
    }
}

/// Segment (0–7): Lage des höchsten gesetzten Bits über `low`.
fn segment(value: i32, low: u32) -> i32 {
    let top = 31 - (value.max(1) as u32).leading_zeros();
    top.saturating_sub(low).min(7) as i32
}

fn encode_alaw(s: i16) -> u8 {
    let s = i32::from(s);
    // Vorzeichenbit 1 = positiv; Betrag in 12 Bit.
    let (sign, mag) = if s >= 0 {
        (0x80, s >> 4)
    } else {
        (0, (-s - 1) >> 4)
    };
    let seg = segment(mag, 3);
    let mantissa = if seg == 0 { mag } else { mag >> (seg - 1) } & 0x0f;
    ((sign | (seg << 4) | mantissa) as u8) ^ 0x55
}

fn decode_alaw(b: u8) -> i16 {
    let b = i32::from(b ^ 0x55);
    let (seg, mantissa) = ((b >> 4) & 7, b & 0x0f);
    let mag = if seg == 0 {
        (mantissa << 4) + 8
    } else {
        ((mantissa << 4) + 0x108) << (seg - 1)
    };
    (if b & 0x80 != 0 { mag } else { -mag }) as i16
}

const ULAW_BIAS: i32 = 0x84;

fn encode_ulaw(s: i16) -> u8 {
    let s = i32::from(s);
    let sign = if s < 0 { 0x80 } else { 0 };
    let mag = s.abs().min(32_635) + ULAW_BIAS;
    let seg = segment(mag, 7);
    let mantissa = (mag >> (seg + 3)) & 0x0f;
    !((sign | (seg << 4) | mantissa) as u8)
}

fn decode_ulaw(b: u8) -> i16 {
    let b = i32::from(!b);
    let mag = ((((b & 0x0f) << 3) + ULAW_BIAS) << ((b >> 4) & 7)) - ULAW_BIAS;
    (if b & 0x80 != 0 { -mag } else { mag }) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bekannte_werte() {
        // Stille und Vollausschlag nach ITU-T G.711.
        assert_eq!(encode_alaw(0), 0xd5);
        assert_eq!(encode_ulaw(0), 0xff);
        assert_eq!(decode_ulaw(0xff), 0);
        assert_eq!(decode_alaw(0xd5), 8);
        assert_eq!(decode_ulaw(0x80), 32_124);
        assert_eq!(decode_ulaw(0x00), -32_124);
        assert_eq!(decode_alaw(0xaa), 32_256);
        assert_eq!(decode_alaw(0x2a), -32_256);
    }

    #[test]
    fn hin_und_zurueck() {
        for c in [Codec::Pcma, Codec::Pcmu] {
            // Jeder Code bleibt beim erneuten Kodieren gleich (µ-law kennt
            // zwei Nullen).
            for b in 0..=255u8 {
                let s = c.decode(&[b]);
                if c == Codec::Pcmu && b == 0x7f {
                    continue;
                }
                assert_eq!(c.encode(&s), [b], "{c:?} {b:#x}");
            }
            // Fehler höchstens etwa 1/16 des Betrags.
            for s in (i16::MIN..=i16::MAX).step_by(7) {
                let d = i32::from(c.decode(&c.encode(&[s]))[0]);
                let err = (d - i32::from(s)).abs();
                assert!(err <= i32::from(s).abs() / 16 + 16, "{c:?} {s} → {d}");
            }
        }
    }
}
