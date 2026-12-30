//! Carrying the FM composite (MPX) over a network, self-contained so it can be lifted into
//! other code.
//!
//! Commercial low-bitrate MPX codecs are licensed products with unpublished formats, so this
//! module doesn't speak any of them. It defines the codec seam ([`MpxEncoder`] /
//! [`MpxDecoder`]): a licensed codec plugs in by implementing those two traits. It also comes
//! with an open codec of its own, [`PcmMpx`]: the composite as 16- or 24-bit samples in
//! numbered packets with a CRC-32, sized for one UDP datagram each. The receiving end puts
//! packets back in order and fills lost ones with silence.
//!
//! Packet layout (all little-endian):
//! `magic "AMPX" | version u8 | bits u8 | channels u8 | reserved u8 | sample_rate u32 |
//!  sequence u32 | first_sample u64 | count u16 | samples ... | crc32 u32`
//! The CRC covers everything before it.
//!
//! The file depends on nothing but `std`.

// An importable library: this app doesn't call every function in it.
#![allow(dead_code)]

pub const MAGIC: &[u8; 4] = b"AMPX";
pub const VERSION: u8 = 1;
const HEADER_LEN: usize = 4 + 4 + 4 + 4 + 8 + 2;
const CRC_LEN: usize = 4;
/// Samples per packet that keep a 24-bit packet inside a 1472-byte UDP payload.
pub const DEFAULT_SAMPLES_PER_PACKET: usize = 480;

/// Turns composite samples (in -1..1) into packets.
pub trait MpxEncoder: Send {
    /// Add samples; every packet completed is handed to `emit`.
    fn push(&mut self, samples: &[f32], emit: &mut dyn FnMut(&[u8]));
    /// Send what's buffered as a short packet.
    fn flush(&mut self, emit: &mut dyn FnMut(&[u8]));
}

/// Turns packets back into composite samples.
pub trait MpxDecoder: Send {
    /// Take one received packet; samples are appended to `out` in order.
    fn receive(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<PacketInfo, MpxError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bits {
    B16 = 16,
    B24 = 24,
}

impl Bits {
    fn bytes(self) -> usize {
        self as usize / 8
    }
    fn from_u8(v: u8) -> Option<Bits> {
        match v {
            16 => Some(Bits::B16),
            24 => Some(Bits::B24),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MpxError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u8),
    UnsupportedFormat,
    BadChecksum,
    /// Arrived after newer packets were already played out; dropped.
    Late { sequence: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketInfo {
    pub sequence: u32,
    pub sample_rate: u32,
    pub samples: usize,
    /// Packets missing just before this one, filled with silence.
    pub lost_before: u32,
}

/// The open PCM codec: encoder and decoder in one type.
pub struct PcmMpx {
    sample_rate: u32,
    bits: Bits,
    per_packet: usize,
    buf: Vec<f32>,
    sequence: u32,
    first_sample: u64,
    // decoder side
    next_sequence: Option<u32>,
    last_count: usize,
}

impl PcmMpx {
    pub fn new(sample_rate: u32, bits: Bits, samples_per_packet: usize) -> Self {
        let per_packet = samples_per_packet.clamp(1, u16::MAX as usize);
        PcmMpx { sample_rate, bits, per_packet, buf: Vec::with_capacity(per_packet), sequence: 0, first_sample: 0, next_sequence: None, last_count: per_packet }
    }

    /// A receiver: the sample rate and format are read from the packets.
    pub fn receiver() -> Self {
        Self::new(0, Bits::B24, DEFAULT_SAMPLES_PER_PACKET)
    }

    /// Bit rate on the wire, packet overhead included (bits per second).
    pub fn bitrate(&self) -> f64 {
        let packet = (HEADER_LEN + CRC_LEN + self.per_packet * self.bits.bytes()) as f64;
        packet * 8.0 * self.sample_rate as f64 / self.per_packet as f64
    }

    fn write_packet(&mut self, emit: &mut dyn FnMut(&[u8])) {
        if self.buf.is_empty() {
            return;
        }
        let n = self.buf.len();
        let mut p = Vec::with_capacity(HEADER_LEN + n * self.bits.bytes() + CRC_LEN);
        p.extend_from_slice(MAGIC);
        p.extend_from_slice(&[VERSION, self.bits as u8, 1, 0]);
        p.extend_from_slice(&self.sample_rate.to_le_bytes());
        p.extend_from_slice(&self.sequence.to_le_bytes());
        p.extend_from_slice(&self.first_sample.to_le_bytes());
        p.extend_from_slice(&(n as u16).to_le_bytes());
        for &x in &self.buf {
            let x = x.clamp(-1.0, 1.0);
            match self.bits {
                Bits::B16 => p.extend_from_slice(&((x * 32767.0).round() as i16).to_le_bytes()),
                Bits::B24 => p.extend_from_slice(&((x * 8_388_607.0).round() as i32).to_le_bytes()[..3]),
            }
        }
        let crc = crc32(&p);
        p.extend_from_slice(&crc.to_le_bytes());
        emit(&p);
        self.sequence = self.sequence.wrapping_add(1);
        self.first_sample += n as u64;
        self.buf.clear();
    }
}

impl MpxEncoder for PcmMpx {
    fn push(&mut self, samples: &[f32], emit: &mut dyn FnMut(&[u8])) {
        for &s in samples {
            self.buf.push(s);
            if self.buf.len() == self.per_packet {
                self.write_packet(emit);
            }
        }
    }

    fn flush(&mut self, emit: &mut dyn FnMut(&[u8])) {
        self.write_packet(emit);
    }
}

impl MpxDecoder for PcmMpx {
    fn receive(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<PacketInfo, MpxError> {
        if packet.len() < HEADER_LEN + CRC_LEN {
            return Err(MpxError::TooShort);
        }
        if &packet[..4] != MAGIC {
            return Err(MpxError::BadMagic);
        }
        if packet[4] != VERSION {
            return Err(MpxError::UnsupportedVersion(packet[4]));
        }
        let bits = Bits::from_u8(packet[5]).ok_or(MpxError::UnsupportedFormat)?;
        if packet[6] != 1 {
            return Err(MpxError::UnsupportedFormat);
        }
        let body = packet.len() - CRC_LEN;
        let crc = u32::from_le_bytes(packet[body..].try_into().unwrap());
        if crc32(&packet[..body]) != crc {
            return Err(MpxError::BadChecksum);
        }
        let rd32 = |o: usize| u32::from_le_bytes(packet[o..o + 4].try_into().unwrap());
        let sample_rate = rd32(8);
        let sequence = rd32(12);
        let count = u16::from_le_bytes(packet[24..26].try_into().unwrap()) as usize;
        if HEADER_LEN + count * bits.bytes() != body {
            return Err(MpxError::TooShort);
        }
        // order: drop late packets, fill gaps with silence
        let mut lost_before = 0;
        if let Some(next) = self.next_sequence {
            let ahead = sequence.wrapping_sub(next);
            if ahead > u32::MAX / 2 {
                return Err(MpxError::Late { sequence });
            }
            lost_before = ahead;
            let fill = (ahead as usize).min(64) * self.last_count;
            out.extend(std::iter::repeat_n(0.0, fill));
        }
        self.next_sequence = Some(sequence.wrapping_add(1));
        self.last_count = count;
        self.sample_rate = sample_rate;
        self.bits = bits;
        let data = &packet[HEADER_LEN..body];
        match bits {
            Bits::B16 => out.extend(data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0)),
            Bits::B24 => out.extend(data.chunks_exact(3).map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_607.0)),
        }
        Ok(PacketInfo { sequence, sample_rate, samples: count, lost_before })
    }
}

/// CRC-32 (IEEE 802.3, the one zip and Ethernet use).
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| 0.8 * (i as f32 * 0.37).sin()).collect()
    }

    fn encode(bits: Bits, input: &[f32]) -> Vec<Vec<u8>> {
        let mut enc = PcmMpx::new(192_000, bits, DEFAULT_SAMPLES_PER_PACKET);
        let mut packets = Vec::new();
        enc.push(input, &mut |p| packets.push(p.to_vec()));
        enc.flush(&mut |p| packets.push(p.to_vec()));
        packets
    }

    #[test]
    fn round_trip_keeps_the_composite() {
        let input = tone(2000);
        for (bits, tol) in [(Bits::B24, 2e-7), (Bits::B16, 4e-5)] {
            let packets = encode(bits, &input);
            assert_eq!(packets.len(), 5); // 4 full + 1 short
            assert!(packets[0].len() <= 1472);
            let mut dec = PcmMpx::receiver();
            let mut out = Vec::new();
            for p in &packets {
                dec.receive(p, &mut out).unwrap();
            }
            assert_eq!(out.len(), input.len());
            let err = input.iter().zip(&out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(err < tol, "{bits:?} {err}");
        }
    }

    #[test]
    fn lost_packets_become_silence_and_late_ones_are_dropped() {
        let packets = encode(Bits::B24, &tone(DEFAULT_SAMPLES_PER_PACKET * 4));
        let mut dec = PcmMpx::receiver();
        let mut out = Vec::new();
        dec.receive(&packets[0], &mut out).unwrap();
        let info = dec.receive(&packets[2], &mut out).unwrap();
        assert_eq!(info.lost_before, 1);
        assert_eq!(out.len(), 3 * DEFAULT_SAMPLES_PER_PACKET);
        assert!(out[DEFAULT_SAMPLES_PER_PACKET..2 * DEFAULT_SAMPLES_PER_PACKET].iter().all(|&x| x == 0.0));
        assert_eq!(dec.receive(&packets[1], &mut out), Err(MpxError::Late { sequence: 1 }));
    }

    #[test]
    fn damaged_packets_are_refused() {
        let mut p = encode(Bits::B24, &tone(100)).remove(0);
        p[40] ^= 0x10;
        assert_eq!(PcmMpx::receiver().receive(&p, &mut Vec::new()), Err(MpxError::BadChecksum));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn bitrate_of_24_bit_composite() {
        let e = PcmMpx::new(192_000, Bits::B24, DEFAULT_SAMPLES_PER_PACKET);
        let mbps = e.bitrate() / 1e6;
        assert!(mbps > 4.6 && mbps < 4.75, "{mbps}");
    }
}
