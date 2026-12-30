//! AES67 audio over IP, self-contained so it can be lifted into other code.
//!
//! AES67 is an open standard: linear PCM in RTP packets over UDP (usually multicast), described
//! by an SDP text and announced with SAP. This module has the parts:
//! - [`RtpHeader`]: the 12-byte RTP header.
//! - [`Aes67Format`] with [`pack_samples`] / [`unpack_samples`]: L16 or L24 big-endian PCM,
//!   interleaved channels.
//! - [`Packetizer`]: interleaved float frames in, one RTP packet per packet time out.
//! - [`Depacketizer`]: RTP packets in, frames out in order, gaps filled with silence, late and
//!   duplicate packets dropped.
//! - [`Sdp`]: writes and reads the session description AES67 devices exchange.
//! - [`sap_packet`]: a SAP announcement carrying an SDP (multicast to 239.255.255.255:9875).
//! - [`Aes67Sender`] / [`Aes67Receiver`]: the above on a `std::net::UdpSocket`.
//!
//! Not included: PTP (IEEE 1588) clock sync. RTP timestamps count samples from a random start,
//! and the SDP says the clock is local. A receiver locked to a PTP grandmaster still plays
//! these streams, though its clock may drift from ours over hours.
//!
//! The file depends on nothing but `std`.

// An importable library: this app doesn't call every function in it.
#![allow(dead_code)]

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

/// RTP payload type AES67 streams use by convention (dynamic range).
pub const PAYLOAD_TYPE: u8 = 96;
/// The SAP announcement address and port.
pub const SAP_ADDR: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 255, 255, 255), 9875);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    L16,
    L24,
}

impl Encoding {
    pub fn bytes(self) -> usize {
        match self {
            Encoding::L16 => 2,
            Encoding::L24 => 3,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Encoding::L16 => "L16",
            Encoding::L24 => "L24",
        }
    }
}

/// What a stream carries. AES67's interoperable default is L24, 48 kHz, 1 ms packets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aes67Format {
    pub encoding: Encoding,
    pub sample_rate: u32,
    pub channels: u16,
    /// Packet time in microseconds (1000 = 1 ms, the AES67 default; 125 and 250 for low latency).
    pub ptime_us: u32,
}

impl Default for Aes67Format {
    fn default() -> Self {
        Aes67Format { encoding: Encoding::L24, sample_rate: 48_000, channels: 2, ptime_us: 1000 }
    }
}

impl Aes67Format {
    /// Frames (samples per channel) in one packet.
    pub fn frames_per_packet(&self) -> usize {
        ((self.sample_rate as u64 * self.ptime_us as u64) / 1_000_000).max(1) as usize
    }
    pub fn payload_bytes(&self) -> usize {
        self.frames_per_packet() * self.channels as usize * self.encoding.bytes()
    }
}

/// The fixed RTP header (no CSRCs, no extension).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtpHeader {
    pub marker: bool,
    pub payload_type: u8,
    pub sequence: u16,
    pub timestamp: u32,
    pub ssrc: u32,
}

impl RtpHeader {
    pub const LEN: usize = 12;

    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(0x80); // version 2, no padding, no extension, no CSRC
        out.push(((self.marker as u8) << 7) | (self.payload_type & 0x7F));
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.timestamp.to_be_bytes());
        out.extend_from_slice(&self.ssrc.to_be_bytes());
    }

    /// Read a header; returns it and where the payload starts (CSRCs and extension skipped).
    pub fn read(p: &[u8]) -> Result<(RtpHeader, usize), Aes67Error> {
        if p.len() < Self::LEN {
            return Err(Aes67Error::TooShort);
        }
        if p[0] >> 6 != 2 {
            return Err(Aes67Error::NotRtp);
        }
        let csrc = (p[0] & 0x0F) as usize;
        let mut start = Self::LEN + 4 * csrc;
        if p[0] & 0x10 != 0 {
            if p.len() < start + 4 {
                return Err(Aes67Error::TooShort);
            }
            let words = u16::from_be_bytes([p[start + 2], p[start + 3]]) as usize;
            start += 4 + 4 * words;
        }
        let mut end = p.len();
        if p[0] & 0x20 != 0 {
            let pad = *p.last().unwrap() as usize;
            end = end.saturating_sub(pad);
        }
        if start > end {
            return Err(Aes67Error::TooShort);
        }
        let h = RtpHeader {
            marker: p[1] & 0x80 != 0,
            payload_type: p[1] & 0x7F,
            sequence: u16::from_be_bytes([p[2], p[3]]),
            timestamp: u32::from_be_bytes([p[4], p[5], p[6], p[7]]),
            ssrc: u32::from_be_bytes([p[8], p[9], p[10], p[11]]),
        };
        Ok((h, start))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Aes67Error {
    TooShort,
    NotRtp,
    WrongPayloadType(u8),
    /// The payload isn't a whole number of frames.
    BadPayloadSize(usize),
    /// Older than what was already played out, or a repeat.
    Late { sequence: u16 },
    BadSdp(String),
}

/// Samples in -1..1, interleaved, to big-endian PCM.
pub fn pack_samples(enc: Encoding, samples: &[f32], out: &mut Vec<u8>) {
    for &x in samples {
        let x = x.clamp(-1.0, 1.0);
        match enc {
            Encoding::L16 => out.extend_from_slice(&((x * 32767.0).round() as i16).to_be_bytes()),
            Encoding::L24 => out.extend_from_slice(&((x * 8_388_607.0).round() as i32).to_be_bytes()[1..]),
        }
    }
}

/// Big-endian PCM to samples in -1..1, interleaved.
pub fn unpack_samples(enc: Encoding, data: &[u8], out: &mut Vec<f32>) {
    match enc {
        Encoding::L16 => out.extend(data.chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]]) as f32 / 32767.0)),
        Encoding::L24 => out.extend(data.chunks_exact(3).map(|b| (i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8) as f32 / 8_388_607.0)),
    }
}

/// Interleaved float frames in, RTP packets out.
pub struct Packetizer {
    pub format: Aes67Format,
    pub ssrc: u32,
    sequence: u16,
    timestamp: u32,
    buf: Vec<f32>,
    first: bool,
}

impl Packetizer {
    /// Random-looking starting sequence number, timestamp and SSRC, as RTP asks.
    pub fn new(format: Aes67Format) -> Self {
        let seed = random_u64();
        Self::with_start(format, seed as u32, (seed >> 32) as u16, (seed >> 16) as u32)
    }

    pub fn with_start(format: Aes67Format, ssrc: u32, sequence: u16, timestamp: u32) -> Self {
        let n = format.frames_per_packet() * format.channels as usize;
        Packetizer { format, ssrc, sequence, timestamp, buf: Vec::with_capacity(n), first: true }
    }

    /// Add interleaved samples; each completed packet is handed to `emit`.
    pub fn push(&mut self, samples: &[f32], emit: &mut dyn FnMut(&[u8])) {
        let per = self.format.frames_per_packet() * self.format.channels as usize;
        let mut pkt = Vec::with_capacity(RtpHeader::LEN + self.format.payload_bytes());
        for &s in samples {
            self.buf.push(s);
            if self.buf.len() == per {
                pkt.clear();
                RtpHeader { marker: self.first, payload_type: PAYLOAD_TYPE, sequence: self.sequence, timestamp: self.timestamp, ssrc: self.ssrc }.write(&mut pkt);
                pack_samples(self.format.encoding, &self.buf, &mut pkt);
                emit(&pkt);
                self.first = false;
                self.sequence = self.sequence.wrapping_add(1);
                self.timestamp = self.timestamp.wrapping_add(self.format.frames_per_packet() as u32);
                self.buf.clear();
            }
        }
    }
}

/// What one received packet amounted to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Received {
    pub sequence: u16,
    pub timestamp: u32,
    pub frames: usize,
    /// Frames of silence put in for packets that never came.
    pub filled_frames: usize,
}

/// RTP packets in, interleaved frames out in order.
pub struct Depacketizer {
    pub format: Aes67Format,
    next_ts: Option<u32>,
    last_seq: Option<u16>,
    /// The SSRC being followed (the first one heard; a new one restarts the stream).
    pub ssrc: Option<u32>,
    /// The RTP payload type to accept; `None` takes any (senders differ: 96, 97, 98...).
    pub payload_type: Option<u8>,
}

impl Depacketizer {
    pub fn new(format: Aes67Format) -> Self {
        Depacketizer { format, next_ts: None, last_seq: None, ssrc: None, payload_type: Some(PAYLOAD_TYPE) }
    }

    pub fn receive(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<Received, Aes67Error> {
        let (h, start) = RtpHeader::read(packet)?;
        if self.payload_type.is_some_and(|pt| pt != h.payload_type) {
            return Err(Aes67Error::WrongPayloadType(h.payload_type));
        }
        let ch = self.format.channels.max(1) as usize;
        let frame_bytes = ch * self.format.encoding.bytes();
        let payload = &packet[start..];
        if payload.len() % frame_bytes != 0 {
            return Err(Aes67Error::BadPayloadSize(payload.len()));
        }
        let frames = payload.len() / frame_bytes;
        if self.ssrc != Some(h.ssrc) {
            self.ssrc = Some(h.ssrc);
            self.next_ts = None;
            self.last_seq = None;
        }
        if let Some(last) = self.last_seq {
            let ahead = h.sequence.wrapping_sub(last);
            if ahead == 0 || ahead > u16::MAX / 2 {
                return Err(Aes67Error::Late { sequence: h.sequence });
            }
        }
        // gaps are measured in the RTP clock, so lost packets of any size are filled exactly
        let mut filled = 0;
        if let Some(ts) = self.next_ts {
            let gap = h.timestamp.wrapping_sub(ts);
            if gap > 0 && gap < self.format.sample_rate {
                filled = gap as usize;
                out.extend(std::iter::repeat_n(0.0, filled * ch));
            }
        }
        unpack_samples(self.format.encoding, payload, out);
        self.last_seq = Some(h.sequence);
        self.next_ts = Some(h.timestamp.wrapping_add(frames as u32));
        Ok(Received { sequence: h.sequence, timestamp: h.timestamp, frames, filled_frames: filled })
    }
}

/// The SDP session description of one AES67 stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Sdp {
    pub session_name: String,
    /// The sender's own address (origin line).
    pub origin: Ipv4Addr,
    pub session_id: u64,
    /// Where the stream goes (usually multicast, e.g. 239.69.x.y) and its port (5004 default).
    pub dest: Ipv4Addr,
    pub port: u16,
    pub ttl: u8,
    pub format: Aes67Format,
}

impl Sdp {
    pub fn to_text(&self) -> String {
        let f = &self.format;
        let ptime = f.ptime_us as f64 / 1000.0;
        let multicast = self.dest.is_multicast();
        let c = if multicast { format!("{}/{}", self.dest, self.ttl) } else { self.dest.to_string() };
        format!(
            "v=0\r\no=- {id} {id} IN IP4 {origin}\r\ns={name}\r\nc=IN IP4 {c}\r\nt=0 0\r\n\
             m=audio {port} RTP/AVP {pt}\r\na=rtpmap:{pt} {enc}/{rate}/{ch}\r\na=ptime:{ptime}\r\n\
             a=recvonly\r\na=ts-refclk:local\r\na=mediaclk:direct=0\r\n",
            id = self.session_id,
            origin = self.origin,
            name = self.session_name,
            port = self.port,
            pt = PAYLOAD_TYPE,
            enc = f.encoding.name(),
            rate = f.sample_rate,
            ch = f.channels,
        )
    }

    /// Read an SDP someone else's device wrote (only the fields an AES67 receiver needs).
    pub fn parse(text: &str) -> Result<Sdp, Aes67Error> {
        let bad = |m: &str| Aes67Error::BadSdp(m.to_string());
        let mut sdp = Sdp { session_name: String::new(), origin: Ipv4Addr::UNSPECIFIED, session_id: 0, dest: Ipv4Addr::UNSPECIFIED, port: 0, ttl: 1, format: Aes67Format::default() };
        let mut pt: Option<u8> = None;
        let mut have_rtpmap = false;
        for line in text.lines().map(str::trim) {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "s" => sdp.session_name = v.to_string(),
                "o" => {
                    let parts: Vec<&str> = v.split_whitespace().collect();
                    if parts.len() >= 6 {
                        sdp.session_id = parts[1].parse().unwrap_or(0);
                        sdp.origin = parts[5].parse().unwrap_or(Ipv4Addr::UNSPECIFIED);
                    }
                }
                "c" => {
                    let addr = v.split_whitespace().nth(2).ok_or_else(|| bad("c= line"))?;
                    let mut it = addr.split('/');
                    sdp.dest = it.next().unwrap_or("").parse().map_err(|_| bad("c= address"))?;
                    if let Some(t) = it.next() {
                        sdp.ttl = t.parse().unwrap_or(1);
                    }
                }
                "m" => {
                    let parts: Vec<&str> = v.split_whitespace().collect();
                    if parts.first() != Some(&"audio") || parts.len() < 4 {
                        continue;
                    }
                    sdp.port = parts[1].parse().map_err(|_| bad("m= port"))?;
                    pt = parts[3].parse().ok();
                }
                "a" => {
                    if let Some(rest) = v.strip_prefix("rtpmap:") {
                        let (num, enc) = rest.split_once(' ').ok_or_else(|| bad("rtpmap"))?;
                        if pt.is_some() && num.parse::<u8>().ok() != pt {
                            continue;
                        }
                        let mut f = enc.split('/');
                        sdp.format.encoding = match f.next() {
                            Some("L24") => Encoding::L24,
                            Some("L16") => Encoding::L16,
                            other => return Err(bad(&format!("encoding {other:?}"))),
                        };
                        sdp.format.sample_rate = f.next().and_then(|x| x.parse().ok()).ok_or_else(|| bad("rtpmap rate"))?;
                        sdp.format.channels = f.next().and_then(|x| x.parse().ok()).unwrap_or(1);
                        have_rtpmap = true;
                    } else if let Some(ms) = v.strip_prefix("ptime:") {
                        let ms: f64 = ms.trim().parse().map_err(|_| bad("ptime"))?;
                        sdp.format.ptime_us = (ms * 1000.0).round() as u32;
                    }
                }
                _ => {}
            }
        }
        if sdp.port == 0 || !have_rtpmap {
            return Err(bad("no audio stream"));
        }
        Ok(sdp)
    }
}

/// A SAP announcement (RFC 2974) carrying an SDP; `delete` withdraws it.
pub fn sap_packet(origin: Ipv4Addr, msg_id_hash: u16, sdp: &str, delete: bool) -> Vec<u8> {
    let mut p = Vec::with_capacity(24 + sdp.len());
    p.push(0x20 | if delete { 0x04 } else { 0 }); // version 1, IPv4, announce/delete
    p.push(0); // no authentication
    p.extend_from_slice(&msg_id_hash.to_be_bytes());
    p.extend_from_slice(&origin.octets());
    p.extend_from_slice(b"application/sdp\0");
    p.extend_from_slice(sdp.as_bytes());
    p
}

/// Sends a stream: frames in, RTP out on a UDP socket (multicast or unicast).
pub struct Aes67Sender {
    socket: UdpSocket,
    dest: SocketAddr,
    pub packetizer: Packetizer,
    pub sent: u64,
    pub errors: u64,
}

impl Aes67Sender {
    /// `bind` is the local interface address to send from (0.0.0.0 for the default one).
    pub fn new(bind: Ipv4Addr, dest: SocketAddr, ttl: u32, format: Aes67Format) -> std::io::Result<Self> {
        let socket = UdpSocket::bind((bind, 0))?;
        if let SocketAddr::V4(d) = dest {
            if d.ip().is_multicast() {
                socket.set_multicast_ttl_v4(ttl)?;
            }
        }
        socket.set_nonblocking(true)?;
        Ok(Aes67Sender { socket, dest, packetizer: Packetizer::new(format), sent: 0, errors: 0 })
    }

    pub fn push(&mut self, interleaved: &[f32]) {
        let (sock, dest) = (&self.socket, self.dest);
        let (mut sent, mut errors) = (0, 0);
        self.packetizer.push(interleaved, &mut |p| match sock.send_to(p, dest) {
            Ok(_) => sent += 1,
            Err(_) => errors += 1,
        });
        self.sent += sent;
        self.errors += errors;
    }

    /// The sending socket, for options `std` has no call for (such as the multicast interface).
    pub fn socket(&self) -> &UdpSocket {
        &self.socket
    }

    pub fn sdp(&self, name: &str, origin: Ipv4Addr) -> Sdp {
        let (dest, port) = match self.dest {
            SocketAddr::V4(d) => (*d.ip(), d.port()),
            SocketAddr::V6(_) => (Ipv4Addr::UNSPECIFIED, 0),
        };
        Sdp { session_name: name.to_string(), origin, session_id: self.packetizer.ssrc as u64, dest, port, ttl: 32, format: self.packetizer.format }
    }
}

/// Receives a stream from a UDP socket; call [`Aes67Receiver::poll`] regularly.
pub struct Aes67Receiver {
    socket: UdpSocket,
    pub depacketizer: Depacketizer,
    buf: Vec<u8>,
    pub received: u64,
    pub dropped: u64,
}

impl Aes67Receiver {
    /// Listen on `port`; for a multicast `group`, join it on `interface` (0.0.0.0 for any).
    pub fn new(group: Ipv4Addr, port: u16, interface: Ipv4Addr, format: Aes67Format) -> std::io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        if group.is_multicast() {
            socket.join_multicast_v4(&group, &interface)?;
        }
        Self::from_socket(socket, format)
    }

    /// Receive on a socket the caller opened (bound, and joined to its group if multicast),
    /// for socket options `std` has no call for, such as sharing a port between receivers.
    pub fn from_socket(socket: UdpSocket, format: Aes67Format) -> std::io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Aes67Receiver { socket, depacketizer: Depacketizer::new(format), buf: vec![0; 9000], received: 0, dropped: 0 })
    }

    pub fn from_sdp(sdp: &Sdp, interface: Ipv4Addr) -> std::io::Result<Self> {
        Self::new(sdp.dest, sdp.port, interface, sdp.format)
    }

    pub fn local_port(&self) -> u16 {
        self.socket.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// Read every packet waiting; frames are appended to `out`.
    pub fn poll(&mut self, out: &mut Vec<f32>) {
        while let Ok(n) = self.socket.recv(&mut self.buf) {
            match self.depacketizer.receive(&self.buf[..n], out) {
                Ok(_) => self.received += 1,
                Err(_) => self.dropped += 1,
            }
        }
    }
}

fn random_u64() -> u64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(n: usize) -> Vec<f32> {
        (0..n * 2).map(|i| 0.7 * (i as f32 * 0.21).sin()).collect()
    }

    #[test]
    fn default_format_is_aes67_interop() {
        let f = Aes67Format::default();
        assert_eq!(f.frames_per_packet(), 48);
        assert_eq!(f.payload_bytes(), 288);
    }

    #[test]
    fn rtp_round_trip_and_loss_fill() {
        let f = Aes67Format::default();
        let mut pk = Packetizer::with_start(f, 0x1234_5678, 65534, 4_294_967_000);
        let mut pkts = Vec::new();
        let input = frames(48 * 4);
        pk.push(&input, &mut |p| pkts.push(p.to_vec()));
        assert_eq!(pkts.len(), 4);
        assert_eq!(pkts[0].len(), 12 + 288);
        let (h, _) = RtpHeader::read(&pkts[0]).unwrap();
        assert!(h.marker && h.payload_type == 96 && h.sequence == 65534);
        let (h3, _) = RtpHeader::read(&pkts[3]).unwrap();
        assert_eq!(h3.sequence, 1); // wrapped
        // all in order: exact (to 24 bits)
        let mut dp = Depacketizer::new(f);
        let mut out = Vec::new();
        for p in &pkts {
            dp.receive(p, &mut out).unwrap();
        }
        let err = input.iter().zip(&out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(out.len() == input.len() && err < 2e-7, "{err}");
        // one lost, one late
        let mut dp = Depacketizer::new(f);
        let mut out = Vec::new();
        dp.receive(&pkts[0], &mut out).unwrap();
        let r = dp.receive(&pkts[2], &mut out).unwrap();
        assert_eq!(r.filled_frames, 48);
        assert_eq!(out.len(), 3 * 48 * 2);
        assert_eq!(dp.receive(&pkts[1], &mut out), Err(Aes67Error::Late { sequence: 65535 }));
    }

    #[test]
    fn sdp_round_trip() {
        let sdp = Sdp {
            session_name: "Station 1 FM".into(),
            origin: Ipv4Addr::new(192, 168, 1, 20),
            session_id: 42,
            dest: Ipv4Addr::new(239, 69, 1, 1),
            port: 5004,
            ttl: 32,
            format: Aes67Format::default(),
        };
        let text = sdp.to_text();
        assert!(text.contains("a=rtpmap:96 L24/48000/2\r\n"));
        assert!(text.contains("c=IN IP4 239.69.1.1/32\r\n"));
        assert!(text.contains("a=ptime:1\r\n"));
        assert_eq!(Sdp::parse(&text).unwrap(), sdp);
        let sap = sap_packet(sdp.origin, 7, &text, false);
        assert_eq!(&sap[..8], &[0x20, 0, 0, 7, 192, 168, 1, 20]);
        assert!(sap[8..].starts_with(b"application/sdp\0v=0"));
    }

    #[test]
    fn sends_and_receives_over_loopback() {
        let f = Aes67Format::default();
        let mut rx = Aes67Receiver::new(Ipv4Addr::LOCALHOST, 0, Ipv4Addr::UNSPECIFIED, f).unwrap();
        let dest = SocketAddr::from((Ipv4Addr::LOCALHOST, rx.local_port()));
        let mut tx = Aes67Sender::new(Ipv4Addr::LOCALHOST, dest, 1, f).unwrap();
        let input = frames(48 * 10);
        tx.push(&input);
        assert_eq!(tx.sent, 10);
        let mut out = Vec::new();
        for _ in 0..100 {
            rx.poll(&mut out);
            if out.len() >= input.len() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(out.len(), input.len());
        assert_eq!(rx.received, 10);
    }
}
