//! Audio devices (through cpal: CoreAudio on macOS, WASAPI on Windows, ALSA on Linux), network
//! streams (AES67, Livewire, MPX over UDP), one engine per station, and the "no device"
//! runner used for previews and screenshots.

use crate::dsp::{StationDsp, TestProgram};
use crate::aes67::{sap_packet, Aes67Error, Aes67Format, Aes67Receiver, Aes67Sender, Encoding, Sdp, SAP_ADDR};
use crate::meters::{get, StationMeters};
use crate::mpx_transport::{Bits, MpxEncoder, PcmMpx, DEFAULT_SAMPLES_PER_PACKET};
use crate::params::StationConfig;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};

/// Output device choice meaning "don't use an output".
pub const NO_DEVICE: &str = "(none)";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    TestProgram,
    Device,
    Aes67,
    Silence,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::TestProgram => "Built-in test programme",
            Source::Device => "Audio input device",
            Source::Aes67 => "AES67 / Livewire stream",
            Source::Silence => "Silence",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Source::TestProgram => "test",
            Source::Device => "device",
            Source::Aes67 => "aes67",
            Source::Silence => "silence",
        }
    }
    pub fn from_key(k: &str) -> Self {
        match k {
            "device" => Source::Device,
            "aes67" => Source::Aes67,
            "silence" => Source::Silence,
            _ => Source::TestProgram,
        }
    }
}

type Ring = Arc<Mutex<VecDeque<(f32, f32)>>>;

/// Everything a station's audio thread shares with the screen.
pub struct StationShared {
    pub cfg: Mutex<StationConfig>,
    pub version: AtomicU64,
    pub meters: StationMeters,
    /// Every 100 ms of audio: (Input AGC dB, input LUFS, output LUFS); the last 60 s.
    pub history: Mutex<VecDeque<(f32, f32, f32)>>,
    /// The input device sends only digital silence (on macOS: usually no microphone permission).
    pub input_silent: AtomicBool,
    /// Frames received from the input device so far.
    pub input_frames: AtomicU64,
    /// Times the input ran dry (drop-outs) and times an output ring ran dry.
    pub input_underruns: AtomicU64,
    pub output_underruns: AtomicU64,
    /// MPX over network: packets sent, and blocks or packets that could not be sent.
    pub mpx_net_packets: AtomicU64,
    pub mpx_net_errors: AtomicU64,
    /// AES67: packets received / refused on the input, packets sent / not sent on the outputs.
    pub aes67_rx_packets: AtomicU64,
    pub aes67_rx_dropped: AtomicU64,
    pub aes67_tx_packets: AtomicU64,
    pub aes67_tx_errors: AtomicU64,
    /// The running AES67 outputs: (output name, its SDP text), for other equipment to load.
    pub aes67_sdp: Mutex<Vec<(String, String)>>,
}

impl StationShared {
    pub fn new(cfg: StationConfig) -> Arc<Self> {
        Arc::new(StationShared {
            cfg: Mutex::new(cfg),
            version: AtomicU64::new(1),
            meters: StationMeters::default(),
            history: Mutex::new(VecDeque::new()),
            input_silent: AtomicBool::new(false),
            input_frames: AtomicU64::new(0),
            input_underruns: AtomicU64::new(0),
            output_underruns: AtomicU64::new(0),
            mpx_net_packets: AtomicU64::new(0),
            mpx_net_errors: AtomicU64::new(0),
            aes67_rx_packets: AtomicU64::new(0),
            aes67_rx_dropped: AtomicU64::new(0),
            aes67_tx_packets: AtomicU64::new(0),
            aes67_tx_errors: AtomicU64::new(0),
            aes67_sdp: Mutex::new(Vec::new()),
        })
    }
    pub fn push(&self, c: &StationConfig) {
        if let Ok(mut g) = self.cfg.lock() {
            *g = c.clone();
            self.version.fetch_add(1, Ordering::Release);
        }
    }
}

/// Pulls input frames from the device ring at the engine rate: linear-interpolation
/// resampling plus a gentle rate trim that keeps about 20 ms buffered (clock drift).
struct InputReader {
    ring: Ring,
    ratio: f64,
    frac: f64,
    a: (f32, f32),
    b: (f32, f32),
    primed: bool,
    target: usize,
    zero_run: u64,
    in_rate: f64,
}

impl InputReader {
    fn fill(&mut self, out: &mut Vec<(f32, f32)>, frames: usize, sh: &StationShared) {
        let Ok(mut q) = self.ring.lock() else {
            out.resize(frames, (0.0, 0.0));
            return;
        };
        if !self.primed {
            if q.len() >= self.target {
                self.primed = true;
            } else {
                out.resize(frames, (0.0, 0.0));
                return;
            }
        }
        let err = ((q.len() as f64 - self.target as f64) / self.target as f64).clamp(-1.0, 1.0);
        let step = self.ratio * (1.0 + 0.002 * err);
        let mut any = false;
        for _ in 0..frames {
            self.frac += step;
            while self.frac >= 1.0 {
                self.frac -= 1.0;
                self.a = self.b;
                match q.pop_front() {
                    Some(v) => {
                        if v.0 != 0.0 || v.1 != 0.0 {
                            any = true;
                        }
                        self.b = v;
                    }
                    None => {
                        if self.primed {
                            sh.input_underruns.fetch_add(1, Ordering::Relaxed);
                        }
                        self.primed = false
                    }
                }
            }
            let t = self.frac as f32;
            out.push((self.a.0 + (self.b.0 - self.a.0) * t, self.a.1 + (self.b.1 - self.a.1) * t));
        }
        drop(q);
        if any {
            self.zero_run = 0;
            sh.input_silent.store(false, Ordering::Relaxed);
        } else {
            self.zero_run += frames as u64;
            if self.zero_run as f64 > 2.0 * self.in_rate.min(48_000.0) && sh.input_frames.load(Ordering::Relaxed) > 0 {
                sh.input_silent.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// Which signal a network output carries.
#[derive(Clone, Copy, PartialEq)]
enum NetFeed {
    /// The composite, one channel (MPX over network).
    Mpx,
    /// What the FM output carries, interleaved stereo (AES67).
    Fm,
    /// HD A, interleaved stereo (AES67).
    Hd,
}

struct NetOut {
    feed: NetFeed,
    tx: SyncSender<Vec<f32>>,
    block: Vec<f32>,
}

impl NetOut {
    fn new(feed: NetFeed, tx: SyncSender<Vec<f32>>) -> Self {
        NetOut { feed, tx, block: Vec::new() }
    }
}

struct Engine {
    dsp: StationDsp,
    seen: u64,
    source: Source,
    test: TestProgram,
    input: Option<InputReader>,
    /// Ring-fed outputs: (which feed: 0 HD A, 1 HD B, 2 Streaming, 3 monitor, ring).
    rings: Vec<(usize, Ring)>,
    hd_max: usize,
    scratch: Vec<(f32, f32)>,
    since_hist: usize,
    /// Network outputs: blocks go to each one's sender thread.
    net: Vec<NetOut>,
}

impl Engine {
    fn new(fs: f32, sh: &StationShared, source: Source, input: Option<InputReader>, rings: Vec<(usize, Ring)>, net: Vec<NetOut>) -> Self {
        let cfg = sh.cfg.lock().map(|g| g.clone()).unwrap_or_default();
        Engine {
            dsp: StationDsp::new(fs, cfg),
            seen: sh.version.load(Ordering::Acquire),
            source,
            test: TestProgram::new(fs),
            input,
            rings,
            hd_max: (fs * 0.2) as usize,
            scratch: Vec::new(),
            since_hist: 0,
            net,
        }
    }

    fn render(&mut self, sh: &StationShared, out: &mut [f32], channels: usize) {
        let start = std::time::Instant::now();
        let v = sh.version.load(Ordering::Acquire);
        if v != self.seen {
            if let Ok(g) = sh.cfg.try_lock() {
                self.dsp.apply(g.clone());
                self.seen = v;
            }
        }
        let ch = channels.max(1);
        let frames = out.len() / ch;
        self.scratch.clear();
        match self.source {
            Source::TestProgram => {
                for _ in 0..frames {
                    self.scratch.push(self.test.next());
                }
            }
            Source::Silence => self.scratch.resize(frames, (0.0, 0.0)),
            Source::Device | Source::Aes67 => match &mut self.input {
                Some(inp) => inp.fill(&mut self.scratch, frames, sh),
                None => self.scratch.resize(frames, (0.0, 0.0)),
            },
        }
        let mut blocks: Vec<Vec<(f32, f32)>> = vec![Vec::new(); self.rings.len()];
        for i in 0..frames {
            let (l, r) = self.scratch[i];
            let o = self.dsp.process(l, r, &sh.meters);
            for n in &mut self.net {
                match n.feed {
                    NetFeed::Mpx => n.block.extend(o.mpx),
                    NetFeed::Fm => n.block.extend([o.fm.0, o.fm.1]),
                    NetFeed::Hd => n.block.extend([o.hd.0, o.hd.1]),
                }
            }
            let base = i * ch;
            if ch == 1 {
                out[base] = 0.5 * (o.fm.0 + o.fm.1);
            } else {
                out[base] = o.fm.0;
                out[base + 1] = o.fm.1;
                for c in 2..ch {
                    out[base + c] = 0.0;
                }
            }
            for (j, (kind, _)) in self.rings.iter().enumerate() {
                blocks[j].push(match kind {
                    0 => o.hd,
                    1 => o.extra[0],
                    2 => o.extra[1],
                    _ => o.monitor,
                });
            }
        }
        for (j, (_, ring)) in self.rings.iter().enumerate() {
            if let Ok(mut q) = ring.lock() {
                q.extend(blocks[j].drain(..));
                while q.len() > self.hd_max {
                    q.pop_front();
                }
            }
        }
        for n in &mut self.net {
            if !n.block.is_empty() {
                let block = std::mem::replace(&mut n.block, Vec::with_capacity(2 * frames));
                if n.tx.try_send(block).is_err() {
                    let errors = if n.feed == NetFeed::Mpx { &sh.mpx_net_errors } else { &sh.aes67_tx_errors };
                    errors.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        self.dsp.publish(&sh.meters, start.elapsed().as_secs_f32());
        self.since_hist += frames;
        let step = (self.dsp.sample_rate() / 10.0) as usize;
        while self.since_hist >= step {
            self.since_hist -= step;
            let m = &sh.meters;
            if let Ok(mut h) = sh.history.try_lock() {
                h.push_back((get(&m.fm.input_agc_db), get(&m.in_lufs_m).max(-70.0), get(&m.fm.lufs_m).max(-70.0)));
                while h.len() > 600 {
                    h.pop_front();
                }
            }
        }
    }
}

pub struct DeviceList {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub host: String,
}

pub fn dev_name(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "Unknown device".into())
}

pub fn list_devices() -> DeviceList {
    let host = cpal::default_host();
    let inputs = host.input_devices().map(|it| it.map(|d| dev_name(&d)).collect()).unwrap_or_default();
    let outputs = host.output_devices().map(|it| it.map(|d| dev_name(&d)).collect()).unwrap_or_default();
    DeviceList { inputs, outputs, host: format!("{:?}", host.id()) }
}

/// A running station: device streams and/or the timed thread.
pub struct Running {
    _streams: Vec<cpal::Stream>,
    stop: Option<Arc<AtomicBool>>,
    /// Tells the AES67 input thread to end.
    net_stop: Arc<AtomicBool>,
    pub desc: String,
    pub devices: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(s) = &self.stop {
            s.store(true, Ordering::Relaxed);
        }
        self.net_stop.store(true, Ordering::Relaxed);
    }
}

fn spawn_timed(shared: Arc<StationShared>, mut engine: Engine, rate: u32, preroll_secs: f32) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::spawn(move || {
        let block = (rate / 100) as usize; // 10 ms
        let mut out = vec![0.0f32; block * 2];
        for _ in 0..(preroll_secs * 100.0) as usize {
            engine.render(&shared, &mut out, 2);
        }
        let t0 = std::time::Instant::now();
        let mut done: u64 = 0;
        while !s2.load(Ordering::Relaxed) {
            engine.render(&shared, &mut out, 2);
            done += block as u64;
            let due = std::time::Duration::from_secs_f64(done as f64 / rate as f64);
            let el = t0.elapsed();
            if due > el {
                std::thread::sleep(due - el);
            }
        }
    });
    stop
}

/// Run a station without any device (meters only; device input becomes silence).
pub fn start_offline(shared: Arc<StationShared>, source: Source, rate: u32, preroll_secs: f32) -> Running {
    let src = if matches!(source, Source::Device | Source::Aes67) { Source::Silence } else { source };
    if let Ok(mut list) = shared.aes67_sdp.lock() {
        list.clear();
    }
    let engine = Engine::new(rate as f32, &shared, src, None, Vec::new(), Vec::new());
    let stop = spawn_timed(shared, engine, rate, preroll_secs);
    Running { _streams: Vec::new(), stop: Some(stop), net_stop: Arc::new(AtomicBool::new(false)), desc: format!("No devices (meters only) @ {rate} Hz"), devices: false }
}

/// Start the thread that packs the composite into packets (mpx_transport.rs) and sends them
/// by UDP. It ends when the engine (the sending half of the channel) goes away.
fn start_mpx_sender(shared: Arc<StationShared>, addr: &str, rate: u32, bits16: bool) -> Result<SyncSender<Vec<f32>>, String> {
    let dest = addr.to_socket_addrs().map_err(|e| format!("{addr}: {e}"))?.next().ok_or(format!("{addr}: no address"))?;
    let sock = UdpSocket::bind(if dest.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).map_err(|e| e.to_string())?;
    shared.mpx_net_packets.store(0, Ordering::Relaxed);
    shared.mpx_net_errors.store(0, Ordering::Relaxed);
    let (tx, rx) = sync_channel::<Vec<f32>>(64);
    std::thread::Builder::new()
        .name("mpx-net".into())
        .spawn(move || {
            let mut enc = PcmMpx::new(rate, if bits16 { Bits::B16 } else { Bits::B24 }, DEFAULT_SAMPLES_PER_PACKET);
            while let Ok(block) = rx.recv() {
                enc.push(&block, &mut |p| {
                    let n = if sock.send_to(p, dest).is_ok() { &shared.mpx_net_packets } else { &shared.mpx_net_errors };
                    n.fetch_add(1, Ordering::Relaxed);
                });
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(tx)
}

/// Where a network stream lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamAddr {
    pub addr: SocketAddrV4,
    /// The Livewire channel number, when the stream was given as one.
    pub livewire: Option<u16>,
}

impl StreamAddr {
    pub fn label(&self) -> String {
        match self.livewire {
            Some(ch) => format!("Livewire channel {ch} ({})", self.addr),
            None => format!("AES67 {}", self.addr),
        }
    }
}

/// Read a stream address: "address:port", or a Livewire channel number (1 to 32767), which
/// stands for the multicast address 239.192.(high byte).(low byte), port 5004.
pub fn stream_addr(text: &str) -> Result<StreamAddr, String> {
    let t = text.trim();
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        return match t.parse::<u16>() {
            Ok(ch @ 1..=32767) => Ok(StreamAddr { addr: SocketAddrV4::new(Ipv4Addr::new(239, 192, (ch >> 8) as u8, ch as u8), 5004), livewire: Some(ch) }),
            _ => Err(format!("{t}: Livewire channels run from 1 to 32767")),
        };
    }
    t.parse().map(|addr| StreamAddr { addr, livewire: None }).map_err(|_| format!("{t}: expected an address and port like 239.69.1.1:5004, or a Livewire channel number"))
}

/// This computer's network interfaces that have an IPv4 address: (name, address).
pub fn list_interfaces() -> Vec<(String, Ipv4Addr)> {
    let mut out: Vec<(String, Ipv4Addr)> = Vec::new();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(a) = &i.addr {
            if !out.iter().any(|(n, _)| *n == i.name) {
                out.push((i.name.clone(), a.ip));
            }
        }
    }
    out
}

/// The address of the interface a station's streams should use (0.0.0.0 = the system's choice).
fn iface_addr(name: &str) -> Result<Ipv4Addr, String> {
    if name.is_empty() {
        return Ok(Ipv4Addr::UNSPECIFIED);
    }
    list_interfaces().into_iter().find(|(n, _)| n == name).map(|(_, ip)| ip).ok_or(format!("Network interface {name} is not connected"))
}

/// Send this socket's multicast packets out of the interface with address `iface`.
fn set_multicast_if(sock: &UdpSocket, iface: Ipv4Addr) -> Result<(), String> {
    socket2::SockRef::from(sock).set_multicast_if_v4(&iface).map_err(|e| format!("Could not use network interface {iface}: {e}"))
}

/// Open the socket a stream is received on. Multicast streams share their port (every
/// Livewire channel is on 5004), so several stations can each listen to their own group.
fn open_stream_socket(a: SocketAddrV4, iface: Ipv4Addr) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    if a.ip().is_multicast() {
        s.set_reuse_address(true)?;
        #[cfg(unix)]
        s.set_reuse_port(true)?;
        // Bound to the group itself, a Unix socket gets that group's packets only, not those
        // of other groups on the same port. Windows can't bind to a group and doesn't need to:
        // it delivers by membership.
        let bind_ip = if cfg!(windows) { Ipv4Addr::UNSPECIFIED } else { *a.ip() };
        s.bind(&SocketAddrV4::new(bind_ip, a.port()).into())?;
        s.join_multicast_v4(a.ip(), &iface)?;
    } else {
        s.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, a.port()).into())?;
    }
    Ok(s.into())
}

pub fn format_label(f: &Aes67Format) -> String {
    format!("{}-bit, {} Hz, {}", f.encoding.bytes() * 8, f.sample_rate, match f.channels { 1 => "mono".to_string(), 2 => "stereo".to_string(), n => format!("{n} channels (the first two are used)") })
}

/// The format of a station's network input: what its settings say, or Livewire's fixed one.
pub fn input_format(cfg: &StationConfig, livewire: bool) -> Aes67Format {
    if livewire {
        return Aes67Format::default();
    }
    Aes67Format { encoding: if cfg.aes67_in_16bit { Encoding::L16 } else { Encoding::L24 }, sample_rate: cfg.aes67_in_rate.clamp(8_000, 384_000), channels: cfg.aes67_in_channels.clamp(1, 64), ptime_us: 1000 }
}

/// Set a station's network input from the SDP text the sending equipment publishes. Returns
/// a line saying what the stream is.
pub fn apply_input_sdp(cfg: &mut StationConfig, text: &str) -> Result<String, String> {
    let sdp = Sdp::parse(text).map_err(|e| match e {
        Aes67Error::BadSdp(m) => format!("Not a usable stream description: {m}"),
        e => format!("Not a usable stream description: {e:?}"),
    })?;
    cfg.aes67_in_addr = format!("{}:{}", sdp.dest, sdp.port);
    cfg.aes67_in_rate = sdp.format.sample_rate;
    cfg.aes67_in_channels = sdp.format.channels;
    cfg.aes67_in_16bit = sdp.format.encoding == Encoding::L16;
    let name = if sdp.session_name.is_empty() { "Stream" } else { &sdp.session_name };
    Ok(format!("{name}: {}, {}", cfg.aes67_in_addr, format_label(&input_format(cfg, false))))
}

/// Start the thread that receives an AES67 or Livewire stream and feeds the input ring, the
/// same one a sound-card input feeds. It ends when `stop` is set.
fn start_aes67_input(shared: Arc<StationShared>, a: StreamAddr, iface: Ipv4Addr, format: Aes67Format, ring: Ring, max_len: usize, stop: Arc<AtomicBool>) -> Result<(), String> {
    let mut rx = open_stream_socket(a.addr, iface).and_then(|s| Aes67Receiver::from_socket(s, format)).map_err(|e| format!("Network input {}: {e}", a.addr))?;
    rx.depacketizer.payload_type = None;
    shared.aes67_rx_packets.store(0, Ordering::Relaxed);
    shared.aes67_rx_dropped.store(0, Ordering::Relaxed);
    let ch = format.channels.max(1) as usize;
    std::thread::Builder::new()
        .name("aes67-in".into())
        .spawn(move || {
            let mut out = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                out.clear();
                rx.poll(&mut out);
                if !out.is_empty() {
                    if let Ok(mut q) = ring.lock() {
                        q.extend(out.chunks_exact(ch).map(|f| (f[0], if ch > 1 { f[1] } else { f[0] })));
                        while q.len() > max_len {
                            q.pop_front();
                        }
                    }
                    shared.input_frames.fetch_add((out.len() / ch) as u64, Ordering::Relaxed);
                }
                shared.aes67_rx_packets.store(rx.received, Ordering::Relaxed);
                shared.aes67_rx_dropped.store(rx.dropped, Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Brings 96 or 192 kHz interleaved stereo down to 48 kHz for the network: a low-pass at
/// 24 kHz (windowed sinc), then every 2nd or 4th frame.
struct Decimator {
    factor: usize,
    taps: Vec<f32>,
    buf: Vec<f32>,
}

impl Decimator {
    fn new(factor: usize) -> Self {
        let n = 32 * factor + 1;
        let mid = (n - 1) as f64 / 2.0;
        let fc = 0.5 / factor as f64; // 24 kHz, in cycles per input sample
        let mut taps: Vec<f64> = (0..n)
            .map(|k| {
                let x = k as f64 - mid;
                let sinc = if x == 0.0 { 2.0 * fc } else { (std::f64::consts::TAU * fc * x).sin() / (std::f64::consts::PI * x) };
                let w = std::f64::consts::TAU * k as f64 / (n - 1) as f64;
                sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Decimator { factor, taps: taps.into_iter().map(|t| t as f32).collect(), buf: Vec::new() }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buf.extend_from_slice(input);
        let mut pos = 0;
        while self.buf.len() / 2 >= pos + self.taps.len() {
            let (mut l, mut r) = (0.0, 0.0);
            for (k, t) in self.taps.iter().enumerate() {
                l += t * self.buf[2 * (pos + k)];
                r += t * self.buf[2 * (pos + k) + 1];
            }
            out.extend([l, r]);
            pos += self.factor;
        }
        self.buf.drain(..2 * pos);
    }
}

/// Start the thread that sends interleaved stereo blocks as a 24-bit stream: AES67 (1 ms
/// packets) or, for a Livewire channel, a Livewire standard stream (5 ms packets). Station
/// rates of 96 and 192 kHz are brought down to 48 kHz. A multicast stream is announced with
/// SAP every 30 s, and its SDP is put in `shared.aes67_sdp` under `label`. The thread ends
/// when the engine (the sending half of the channel) goes away.
fn start_aes67_sender(shared: Arc<StationShared>, label: &str, name: String, dest: StreamAddr, iface: Ipv4Addr, rate: u32) -> Result<(SyncSender<Vec<f32>>, Aes67Format), String> {
    let factor = match rate {
        96_000 => 2,
        192_000 => 4,
        _ => 1,
    };
    let format = Aes67Format { sample_rate: rate / factor as u32, ptime_us: if dest.livewire.is_some() { 5000 } else { 1000 }, ..Aes67Format::default() };
    if dest.livewire.is_some() && format.sample_rate != 48_000 {
        return Err(format!("{label}: Livewire needs a station rate of 48000, 96000 or 192000 Hz"));
    }
    let multicast = dest.addr.ip().is_multicast();
    let mut tx = Aes67Sender::new(iface, SocketAddr::V4(dest.addr), 32, format).map_err(|e| format!("{label} network output {}: {e}", dest.addr))?;
    let sap = UdpSocket::bind((iface, 0)).map_err(|e| e.to_string())?;
    // our own address for the SDP's origin line: the chosen interface, or the one on the
    // route to the destination
    let origin = if !iface.is_unspecified() {
        if multicast {
            set_multicast_if(tx.socket(), iface)?;
            set_multicast_if(&sap, iface)?;
        }
        iface
    } else {
        let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
        match probe.connect(dest.addr).and_then(|_| probe.local_addr()) {
            Ok(SocketAddr::V4(a)) => *a.ip(),
            _ => Ipv4Addr::UNSPECIFIED,
        }
    };
    let sdp = tx.sdp(&name, origin).to_text();
    let announce = multicast.then(|| sap_packet(origin, tx.packetizer.ssrc as u16, &sdp, false));
    if let Ok(mut list) = shared.aes67_sdp.lock() {
        list.push((label.to_string(), sdp));
    }
    let (ch_tx, ch_rx) = sync_channel::<Vec<f32>>(64);
    std::thread::Builder::new()
        .name("aes67-out".into())
        .spawn(move || {
            let mut last_sap: Option<std::time::Instant> = None;
            let (mut sent, mut errors) = (0, 0);
            let mut decimator = (factor > 1).then(|| Decimator::new(factor));
            let mut at_48k = Vec::new();
            while let Ok(block) = ch_rx.recv() {
                match decimator.as_mut() {
                    Some(d) => {
                        at_48k.clear();
                        d.process(&block, &mut at_48k);
                        tx.push(&at_48k);
                    }
                    None => tx.push(&block),
                }
                shared.aes67_tx_packets.fetch_add(tx.sent - sent, Ordering::Relaxed);
                shared.aes67_tx_errors.fetch_add(tx.errors - errors, Ordering::Relaxed);
                (sent, errors) = (tx.sent, tx.errors);
                if let Some(p) = &announce {
                    if last_sap.is_none_or(|t| t.elapsed().as_secs() >= 30) {
                        let _ = sap.send_to(p, SAP_ADDR);
                        last_sap = Some(std::time::Instant::now());
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((ch_tx, format))
}

fn find_device(host: &cpal::Host, name: Option<&str>, input: bool) -> Option<cpal::Device> {
    if let Some(n) = name {
        let found = if input {
            host.input_devices().ok().and_then(|mut it| it.find(|d| dev_name(d) == n))
        } else {
            host.output_devices().ok().and_then(|mut it| it.find(|d| dev_name(d) == n))
        };
        if found.is_some() {
            return found;
        }
    }
    if input { host.default_input_device() } else { host.default_output_device() }
}

const FORMATS: [cpal::SampleFormat; 5] =
    [cpal::SampleFormat::F32, cpal::SampleFormat::I16, cpal::SampleFormat::I32, cpal::SampleFormat::U16, cpal::SampleFormat::F64];

/// A supported config at `rate` (any format we can convert), or None.
fn config_at(dev: &cpal::Device, rate: u32, input: bool) -> Option<(cpal::StreamConfig, cpal::SampleFormat)> {
    let ranges: Vec<cpal::SupportedStreamConfigRange> = if input {
        dev.supported_input_configs().ok()?.collect()
    } else {
        dev.supported_output_configs().ok()?.collect()
    };
    for fmt in FORMATS {
        if let Some(r) = ranges
            .iter()
            .filter(|r| r.sample_format() == fmt && r.min_sample_rate() <= rate && rate <= r.max_sample_rate())
            .min_by_key(|r| (r.channels() as i32 - 2).abs())
        {
            return Some((cpal::StreamConfig { channels: r.channels(), sample_rate: rate, buffer_size: cpal::BufferSize::Default }, fmt));
        }
    }
    None
}

fn default_config(dev: &cpal::Device, input: bool) -> Result<(cpal::StreamConfig, cpal::SampleFormat), String> {
    let c = if input { dev.default_input_config() } else { dev.default_output_config() }.map_err(|e| e.to_string())?;
    Ok((c.config(), c.sample_format()))
}

fn build_output_t<T>(dev: &cpal::Device, cfg: cpal::StreamConfig, mut f: impl FnMut(&mut [f32]) + Send + 'static) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let mut scratch: Vec<f32> = Vec::new();
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |data: &mut [T], _| {
            scratch.resize(data.len(), 0.0);
            f(&mut scratch);
            for (d, s) in data.iter_mut().zip(scratch.iter()) {
                *d = T::from_sample(*s);
            }
        },
        |e| eprintln!("output stream error: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

fn build_output(dev: &cpal::Device, cfg: cpal::StreamConfig, fmt: cpal::SampleFormat, f: impl FnMut(&mut [f32]) + Send + 'static) -> Result<cpal::Stream, String> {
    match fmt {
        cpal::SampleFormat::F32 => build_output_t::<f32>(dev, cfg, f),
        cpal::SampleFormat::I16 => build_output_t::<i16>(dev, cfg, f),
        cpal::SampleFormat::I32 => build_output_t::<i32>(dev, cfg, f),
        cpal::SampleFormat::U16 => build_output_t::<u16>(dev, cfg, f),
        cpal::SampleFormat::F64 => build_output_t::<f64>(dev, cfg, f),
        other => Err(format!("unsupported sample format {other:?}")),
    }
}

fn build_input_t<T>(dev: &cpal::Device, cfg: cpal::StreamConfig, ring: Ring, sh: Arc<StationShared>, max_len: usize) -> Result<cpal::Stream, String>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let ch = cfg.channels.max(1) as usize;
    dev.build_input_stream::<T, _, _>(
        cfg,
        move |data: &[T], _| {
            if let Ok(mut q) = ring.lock() {
                for fr in data.chunks(ch) {
                    let l = f32::from_sample(fr[0]);
                    let r = if fr.len() > 1 { f32::from_sample(fr[1]) } else { l };
                    q.push_back((l, r));
                }
                while q.len() > max_len {
                    q.pop_front();
                }
            }
            sh.input_frames.fetch_add((data.len() / ch) as u64, Ordering::Relaxed);
        },
        |e| eprintln!("input stream error: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

fn build_input(dev: &cpal::Device, cfg: cpal::StreamConfig, fmt: cpal::SampleFormat, ring: Ring, sh: Arc<StationShared>, max_len: usize) -> Result<cpal::Stream, String> {
    match fmt {
        cpal::SampleFormat::F32 => build_input_t::<f32>(dev, cfg, ring, sh, max_len),
        cpal::SampleFormat::I16 => build_input_t::<i16>(dev, cfg, ring, sh, max_len),
        cpal::SampleFormat::I32 => build_input_t::<i32>(dev, cfg, ring, sh, max_len),
        cpal::SampleFormat::U16 => build_input_t::<u16>(dev, cfg, ring, sh, max_len),
        cpal::SampleFormat::F64 => build_input_t::<f64>(dev, cfg, ring, sh, max_len),
        other => Err(format!("unsupported sample format {other:?}")),
    }
}

/// Start a station on its devices.
pub fn start_station(shared: Arc<StationShared>, cfg: &StationConfig) -> Result<Running, String> {
    let host = cpal::default_host();
    let source = Source::from_key(&cfg.source);
    let want_fm = cfg.fm_output_device.as_deref() != Some(NO_DEVICE);
    let want_hd = cfg.hd_core && cfg.hd_output_device.is_some() && cfg.hd_output_device.as_deref() != Some(NO_DEVICE);
    let mut notes: Vec<String> = Vec::new();

    // The FM output decides the engine rate (its own default when it can't do the chosen one).
    let mut rate = cfg.sample_rate;
    let mut fm_dev_cfg = None;
    if want_fm {
        let dev = find_device(&host, cfg.fm_output_device.as_deref(), false).ok_or("No output device found")?;
        let (c, f) = match config_at(&dev, rate, false) {
            Some(x) => x,
            None => {
                let d = default_config(&dev, false)?;
                notes.push(format!("{} can't run at {} Hz, using {} Hz", dev_name(&dev), rate, d.0.sample_rate));
                rate = d.0.sample_rate;
                d
            }
        };
        fm_dev_cfg = Some((dev, c, f));
    }

    let mut streams = Vec::new();
    let mut desc = Vec::new();

    // input
    let mut input = None;
    if source == Source::Device {
        let dev = find_device(&host, cfg.input_device.as_deref(), true).ok_or("No input device found")?;
        let (c, f) = match config_at(&dev, rate, true) {
            Some(x) => x,
            None => default_config(&dev, true)?,
        };
        let in_rate = c.sample_rate;
        let ring: Ring = Arc::new(Mutex::new(VecDeque::with_capacity(in_rate as usize)));
        shared.input_frames.store(0, Ordering::Relaxed);
        shared.input_silent.store(false, Ordering::Relaxed);
        let s = build_input(&dev, c, f, ring.clone(), shared.clone(), (in_rate / 4) as usize).map_err(|e| format!("Could not open the input {}: {e}", dev_name(&dev)))?;
        s.play().map_err(|e| e.to_string())?;
        desc.push(format!("In: {}{}", dev_name(&dev), if in_rate != rate { format!(" ({in_rate} Hz, converted)") } else { String::new() }));
        streams.push(s);
        input = Some(InputReader {
            ring,
            ratio: in_rate as f64 / rate as f64,
            frac: 0.0,
            a: (0.0, 0.0),
            b: (0.0, 0.0),
            primed: false,
            target: (in_rate as usize / 50).max(64),
            zero_run: 0,
            in_rate: in_rate as f64,
        });
    }

    let net_stop = Arc::new(AtomicBool::new(false));
    let iface = iface_addr(&cfg.net_interface);
    if source == Source::Aes67 {
        let from = stream_addr(&cfg.aes67_in_addr)?;
        let format = input_format(cfg, from.livewire.is_some());
        let in_rate = format.sample_rate;
        let ring: Ring = Arc::new(Mutex::new(VecDeque::with_capacity(in_rate as usize)));
        shared.input_frames.store(0, Ordering::Relaxed);
        shared.input_silent.store(false, Ordering::Relaxed);
        start_aes67_input(shared.clone(), from, iface.clone()?, format, ring.clone(), (in_rate / 4) as usize, net_stop.clone())?;
        desc.push(format!("In: {}{}", from.label(), if in_rate != rate { format!(" ({in_rate} Hz, converted)") } else { String::new() }));
        input = Some(InputReader {
            ring,
            ratio: in_rate as f64 / rate as f64,
            frac: 0.0,
            a: (0.0, 0.0),
            b: (0.0, 0.0),
            primed: false,
            target: (in_rate as usize / 50).max(64),
            zero_run: 0,
            in_rate: in_rate as f64,
        });
    }

    // ring-fed outputs: HD A, HD B, Streaming and the Client Audio monitor
    let mut rings: Vec<(usize, Ring)> = Vec::new();
    let mut wanted: Vec<(usize, Option<String>, f32, &str)> = Vec::new();
    if want_hd {
        wanted.push((0, cfg.hd_output_device.clone(), 20.0, "HD A"));
    }
    for (i, e) in cfg.extra.iter().enumerate() {
        if e.enabled && e.output_device.is_some() && e.output_device.as_deref() != Some(NO_DEVICE) {
            wanted.push((1 + i, e.output_device.clone(), 20.0, if i == 0 { "HD B" } else { "Streaming" }));
        }
    }
    if cfg.monitor_on {
        wanted.push((3, cfg.monitor_device.clone(), cfg.monitor_buffer_ms, "Client Audio"));
    }
    for (kind, dev_name_opt, buffer_ms, label) in wanted {
        let dev = find_device(&host, dev_name_opt.as_deref(), false).ok_or(format!("{label} output device not found"))?;
        match config_at(&dev, rate, false) {
            Some((c, f)) => {
                let ring: Ring = Arc::new(Mutex::new(VecDeque::new()));
                let r2 = ring.clone();
                let sh2 = shared.clone();
                let ch = c.channels.max(1) as usize;
                let prime = ((buffer_ms.clamp(5.0, 500.0) * 0.001 * rate as f32) as usize).max(64);
                let mut primed = false;
                let s = build_output(&dev, c, f, move |data: &mut [f32]| {
                    let frames = data.len() / ch;
                    if let Ok(mut q) = r2.lock() {
                        if !primed && q.len() >= prime.max(frames) {
                            primed = true;
                        }
                        for i in 0..frames {
                            let v = if primed { q.pop_front().unwrap_or((0.0, 0.0)) } else { (0.0, 0.0) };
                            data[i * ch] = v.0;
                            if ch > 1 {
                                data[i * ch + 1] = v.1;
                            }
                        }
                        if primed && q.is_empty() {
                            primed = false;
                            sh2.output_underruns.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                })
                .map_err(|e| format!("Could not open the {label} output: {e}"))?;
                s.play().map_err(|e| e.to_string())?;
                desc.push(format!("{label}: {}", dev_name(&dev)));
                streams.push(s);
                rings.push((kind, ring));
            }
            None => notes.push(format!("{label} output {} can't run at {rate} Hz", dev_name(&dev))),
        }
    }

    // network outputs: AES67 / Livewire, then MPX
    let mut net = Vec::new();
    if let Ok(mut list) = shared.aes67_sdp.lock() {
        list.clear();
    }
    shared.aes67_tx_packets.store(0, Ordering::Relaxed);
    shared.aes67_tx_errors.store(0, Ordering::Relaxed);
    for (on, feed, label, addr) in [(cfg.aes67_fm_out && cfg.fm_core, NetFeed::Fm, "FM", &cfg.aes67_fm_addr), (cfg.aes67_hd_out && cfg.hd_core, NetFeed::Hd, "HD A", &cfg.aes67_hd_addr)] {
        if on {
            let started = iface.clone().and_then(|iface| {
                let dest = stream_addr(addr)?;
                let (tx, format) = start_aes67_sender(shared.clone(), label, format!("{} {label}", cfg.name), dest, iface, rate)?;
                Ok((dest, tx, format))
            });
            match started {
                Ok((dest, tx, format)) => {
                    desc.push(format!("{label} out: {}", dest.label()));
                    if format.sample_rate != 48_000 {
                        notes.push(format!("{label} network output runs at {} Hz; other equipment expects 48000", format.sample_rate));
                    }
                    net.push(NetOut::new(feed, tx));
                }
                Err(e) => notes.push(e),
            }
        }
    }
    if cfg.mpx_net && cfg.fm_core && cfg.stereo_gen {
        if rate < 192_000 {
            notes.push("MPX over network needs 192 kHz".into());
        } else {
            match start_mpx_sender(shared.clone(), &cfg.mpx_net_addr, rate, cfg.mpx_net_16bit) {
                Ok(tx) => {
                    desc.push(format!("MPX net: {}", cfg.mpx_net_addr));
                    net.push(NetOut::new(NetFeed::Mpx, tx));
                }
                Err(e) => notes.push(format!("MPX over network: {e}")),
            }
        }
    }

    let mut engine = Engine::new(rate as f32, &shared, source, input, rings, net);
    let mut stop = None;
    match fm_dev_cfg {
        Some((dev, c, f)) => {
            let sh = shared.clone();
            let ch = c.channels as usize;
            let s = build_output(&dev, c, f, move |data: &mut [f32]| engine.render(&sh, data, ch)).map_err(|e| format!("Could not open the FM output {}: {e}", dev_name(&dev)))?;
            s.play().map_err(|e| e.to_string())?;
            desc.push(format!("FM: {}", dev_name(&dev)));
            streams.push(s);
        }
        None => {
            stop = Some(spawn_timed(shared.clone(), engine, rate, 0.0));
            desc.push("FM: no output".into());
        }
    }
    let mut d = format!("{}  @ {} Hz", desc.join("  ·  "), rate);
    if !notes.is_empty() {
        d.push_str(&format!("  ({})", notes.join("; ")));
    }
    Ok(Running { _streams: streams, stop, net_stop, desc: d, devices: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpx_transport::MpxDecoder;

    /// One station sends its HD A output as AES67; a second station takes that stream as its
    /// input. Audio arrives, nothing is refused, and the stream's SDP describes it.
    #[test]
    fn aes67_output_feeds_an_aes67_input() {
        let port = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let addr = format!("127.0.0.1:{port}");
        let no_dev = Some(NO_DEVICE.to_string());

        let mut rx_cfg = StationConfig { source: Source::Aes67.key().into(), fm_output_device: no_dev.clone(), aes67_in_addr: addr.clone(), ..StationConfig::default() };
        rx_cfg.sample_rate = 48_000;
        let rx_shared = StationShared::new(rx_cfg.clone());
        let rx = start_station(rx_shared.clone(), &rx_cfg).unwrap();
        assert!(rx.desc.contains("In: AES67"), "{}", rx.desc);

        let tx_cfg = StationConfig { source: Source::TestProgram.key().into(), fm_output_device: no_dev, hd_core: true, aes67_hd_out: true, aes67_hd_addr: addr, ..StationConfig::default() };
        let tx_shared = StationShared::new(tx_cfg.clone());
        let tx = start_station(tx_shared.clone(), &tx_cfg).unwrap();
        assert!(tx.desc.contains("HD A out: AES67"), "{}", tx.desc);
        let sdp = tx_shared.aes67_sdp.lock().unwrap().clone();
        assert_eq!(sdp.len(), 1);
        assert_eq!(sdp[0].0, "HD A");
        assert!(sdp[0].1.contains(&format!("m=audio {port} RTP/AVP 96")) && sdp[0].1.contains("a=rtpmap:96 L24/48000/2"), "{}", sdp[0].1);

        std::thread::sleep(std::time::Duration::from_secs(3));
        let sent = tx_shared.aes67_tx_packets.load(Ordering::Relaxed);
        let got = rx_shared.aes67_rx_packets.load(Ordering::Relaxed);
        let in_lufs = get(&rx_shared.meters.in_lufs_s);
        drop(tx);
        drop(rx);
        assert!(sent > 2000, "sent {sent}");
        assert!(got > 2000 && got <= sent, "received {got} of {sent}");
        assert_eq!(tx_shared.aes67_tx_errors.load(Ordering::Relaxed), 0);
        assert_eq!(rx_shared.aes67_rx_dropped.load(Ordering::Relaxed), 0);
        assert!(!rx_shared.input_silent.load(Ordering::Relaxed));
        assert!(in_lufs > -40.0, "input loudness {in_lufs} LUFS");
    }

    #[test]
    fn livewire_channel_numbers_map_to_multicast_addresses() {
        let a = stream_addr(" 1201 ").unwrap();
        assert_eq!(a.addr, "239.192.4.177:5004".parse().unwrap());
        assert_eq!(a.livewire, Some(1201));
        assert_eq!(stream_addr("32767").unwrap().addr, "239.192.127.255:5004".parse().unwrap());
        assert!(stream_addr("0").is_err() && stream_addr("32768").is_err() && stream_addr("studio").is_err());
        let b = stream_addr("239.69.1.1:5004").unwrap();
        assert_eq!((b.addr.port(), b.livewire), (5004, None));
    }

    fn tone(rate: f32, hz: f32, frames: usize, start: usize) -> Vec<f32> {
        (start..start + frames).flat_map(|i| [0.5 * (std::f32::consts::TAU * hz * i as f32 / rate).sin(); 2]).collect()
    }

    #[test]
    fn decimator_keeps_audio_and_removes_what_would_alias() {
        for (factor, rate) in [(2, 96_000.0), (4, 192_000.0)] {
            let peak = |hz: f32| {
                let mut out = Vec::new();
                Decimator::new(factor).process(&tone(rate, hz, rate as usize / 10, 0), &mut out);
                assert!((out.len() as i64 / 2 - 4800).abs() <= 40, "{}", out.len());
                out[200..].iter().fold(0.0f32, |a, x| a.max(x.abs()))
            };
            assert!((peak(1_000.0) - 0.5).abs() < 0.005, "{factor}: 1 kHz {}", peak(1_000.0));
            assert!((peak(15_000.0) - 0.5).abs() < 0.01, "{factor}: 15 kHz {}", peak(15_000.0));
            assert!(peak(30_000.0) < 0.001, "{factor}: 30 kHz {}", peak(30_000.0));
        }
    }

    /// A 192 kHz station output sent to a Livewire channel goes out as Livewire's standard
    /// stream: 48 kHz, 24-bit stereo, 240 frames (5 ms) in every packet.
    #[test]
    fn livewire_output_is_48k_in_5_ms_packets() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_nonblocking(true).unwrap();
        let dest = StreamAddr { addr: match rx.local_addr().unwrap() { SocketAddr::V4(a) => a, _ => unreachable!() }, livewire: Some(1) };
        let shared = StationShared::new(StationConfig::default());
        let (tx, format) = start_aes67_sender(shared.clone(), "FM", "Test FM".into(), dest, Ipv4Addr::UNSPECIFIED, 192_000).unwrap();
        assert_eq!((format.sample_rate, format.frames_per_packet()), (48_000, 240));
        assert!(start_aes67_sender(shared.clone(), "FM", "x".into(), dest, Ipv4Addr::UNSPECIFIED, 44_100).is_err());

        let mut dp = crate::aes67::Depacketizer::new(format);
        let (mut audio, mut packets, mut buf) = (Vec::new(), 0, [0u8; 2048]);
        let mut drain = |audio: &mut Vec<f32>, packets: &mut usize| {
            while let Ok(n) = rx.recv(&mut buf) {
                assert_eq!(n, 12 + 240 * 6);
                assert_eq!(dp.receive(&buf[..n], audio).unwrap().filled_frames, 0);
                *packets += 1;
            }
        };
        for i in 0..100 {
            tx.send(tone(192_000.0, 1_000.0, 1920, i * 1920)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1));
            drain(&mut audio, &mut packets);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        drain(&mut audio, &mut packets);
        assert!((198..=200).contains(&packets), "{packets} packets");
        let peak = audio[2000..].iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert!((peak - 0.5).abs() < 0.005, "peak {peak}");
        assert_eq!(shared.aes67_tx_errors.load(Ordering::Relaxed), 0);
        assert!(shared.aes67_sdp.lock().unwrap()[0].1.contains("a=ptime:5\r\n"));
    }

    /// The input is set up from another device's SDP: here 16-bit mono at 44.1 kHz with
    /// payload type 97, sent straight to this computer.
    #[test]
    fn input_follows_a_pasted_sdp() {
        let port = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let sdp = format!("v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=Desk PGM\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\nm=audio {port} RTP/AVP 97\r\na=rtpmap:97 L16/44100/1\r\na=ptime:1\r\n");
        let mut cfg = StationConfig { source: Source::Aes67.key().into(), fm_output_device: Some(NO_DEVICE.to_string()), ..StationConfig::default() };
        let said = apply_input_sdp(&mut cfg, &sdp).unwrap();
        assert_eq!(said, format!("Desk PGM: 127.0.0.1:{port}, 16-bit, 44100 Hz, mono"));
        assert!(apply_input_sdp(&mut cfg.clone(), "hello").is_err());
        let shared = StationShared::new(cfg.clone());
        let running = start_station(shared.clone(), &cfg).unwrap();
        assert!(running.desc.contains("44100 Hz, converted"), "{}", running.desc);

        let format = Aes67Format { encoding: Encoding::L16, sample_rate: 44_100, channels: 1, ptime_us: 1000 };
        let mut pk = crate::aes67::Packetizer::new(format);
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let begun = std::time::Instant::now();
        let mut sent_frames = 0usize;
        while begun.elapsed().as_secs_f32() < 3.0 {
            let due = (begun.elapsed().as_secs_f32() * 44_100.0) as usize;
            let block: Vec<f32> = (sent_frames..due).map(|i| 0.5 * (std::f32::consts::TAU * 1_000.0 * i as f32 / 44_100.0).sin()).collect();
            sent_frames = due;
            pk.push(&block, &mut |p| {
                let mut p = p.to_vec();
                p[1] = (p[1] & 0x80) | 97;
                sock.send_to(&p, ("127.0.0.1", port)).unwrap();
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let in_lufs = get(&shared.meters.in_lufs_s);
        drop(running);
        assert!(shared.aes67_rx_packets.load(Ordering::Relaxed) > 2500);
        assert_eq!(shared.aes67_rx_dropped.load(Ordering::Relaxed), 0);
        assert!(in_lufs > -20.0, "input loudness {in_lufs} LUFS");
    }

    /// Two stations on one Livewire channel over real multicast, on the first network
    /// interface that isn't loopback (run with --ignored; needs a connected network).
    #[test]
    #[ignore]
    fn livewire_channel_round_trip_over_multicast() {
        let nic = list_interfaces().into_iter().find(|(_, ip)| !ip.is_loopback()).map(|(n, _)| n).unwrap_or_default();
        println!("interfaces {:?}, using {nic:?}", list_interfaces());
        let no_dev = Some(NO_DEVICE.to_string());
        let rx_cfg = StationConfig { source: Source::Aes67.key().into(), fm_output_device: no_dev.clone(), aes67_in_addr: "32001".into(), net_interface: nic.clone(), ..StationConfig::default() };
        let rx_shared = StationShared::new(rx_cfg.clone());
        let rx = start_station(rx_shared.clone(), &rx_cfg).unwrap();
        let tx_cfg = StationConfig { source: Source::TestProgram.key().into(), fm_output_device: no_dev, aes67_fm_out: true, aes67_fm_addr: "32001".into(), net_interface: nic, ..StationConfig::default() };
        let tx_shared = StationShared::new(tx_cfg.clone());
        let tx = start_station(tx_shared.clone(), &tx_cfg).unwrap();
        println!("{}\n{}", rx.desc, tx.desc);
        std::thread::sleep(std::time::Duration::from_secs(3));
        let (sent, got) = (tx_shared.aes67_tx_packets.load(Ordering::Relaxed), rx_shared.aes67_rx_packets.load(Ordering::Relaxed));
        let in_lufs = get(&rx_shared.meters.in_lufs_s);
        drop(tx);
        drop(rx);
        println!("sent {sent}, received {got}, input {in_lufs} LUFS");
        assert!(sent > 500 && got > 500 && got <= sent, "sent {sent}, received {got}");
        assert_eq!(rx_shared.aes67_rx_dropped.load(Ordering::Relaxed), 0);
        assert!(in_lufs > -40.0);
    }

    /// Two stations listen to two Livewire channels (same port, different groups) at once;
    /// each hears only its own channel (run with --ignored; needs a connected network).
    #[test]
    #[ignore]
    fn two_livewire_inputs_share_the_port_without_mixing() {
        let no_dev = Some(NO_DEVICE.to_string());
        let station = |cfg: StationConfig| {
            let shared = StationShared::new(cfg.clone());
            let running = start_station(shared.clone(), &cfg).unwrap();
            (shared, running)
        };
        let listen = |ch: &str| station(StationConfig { source: Source::Aes67.key().into(), fm_output_device: no_dev.clone(), aes67_in_addr: ch.into(), ..StationConfig::default() });
        let (a, _a) = listen("32002");
        let (b, _b) = listen("32003");
        // only channel 32002 carries a stream
        let (tx, _tx) = station(StationConfig { source: Source::TestProgram.key().into(), fm_output_device: no_dev.clone(), aes67_fm_out: true, aes67_fm_addr: "32002".into(), ..StationConfig::default() });
        std::thread::sleep(std::time::Duration::from_secs(3));
        let sent = tx.aes67_tx_packets.load(Ordering::Relaxed);
        let (got_a, got_b) = (a.aes67_rx_packets.load(Ordering::Relaxed), b.aes67_rx_packets.load(Ordering::Relaxed));
        println!("sent {sent}, channel 32002 received {got_a}, channel 32003 received {got_b}");
        assert!(sent > 500 && got_a > 500, "sent {sent}, received {got_a}");
        assert_eq!(got_b, 0);
        assert_eq!(a.aes67_rx_dropped.load(Ordering::Relaxed) + b.aes67_rx_dropped.load(Ordering::Relaxed), 0);
    }

    /// A station with no sound card sends its 192 kHz composite by UDP; the packets decode
    /// in order, without loss, to a signal carrying pilot, RDS and programme.
    #[test]
    fn mpx_over_network_reaches_a_receiver() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let mut cfg = StationConfig::default();
        cfg.source = Source::TestProgram.key().into();
        cfg.fm_output_device = Some(NO_DEVICE.into());
        cfg.sample_rate = 192_000;
        cfg.mpx_net = true;
        cfg.mpx_net_addr = rx.local_addr().unwrap().to_string();
        let shared = StationShared::new(cfg.clone());
        let running = start_station(shared.clone(), &cfg).unwrap();
        assert!(running.desc.contains("MPX net"), "{}", running.desc);

        let mut dec = PcmMpx::receiver();
        let mut out = Vec::new();
        let mut buf = [0u8; 2048];
        let mut lost = 0;
        while out.len() < 192_000 {
            let n = rx.recv(&mut buf).expect("a packet within 5 s");
            let info = dec.receive(&buf[..n], &mut out).unwrap();
            assert_eq!(info.sample_rate, 192_000);
            lost += info.lost_before;
        }
        drop(running);
        assert_eq!(lost, 0);
        let peak = out.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(peak > 0.2 && peak <= 1.05, "composite peak {peak}");
        assert!(shared.mpx_net_packets.load(Ordering::Relaxed) >= 400);
        assert_eq!(shared.mpx_net_errors.load(Ordering::Relaxed), 0);
    }
    /// Opens the default output with silence for half a second (run with --ignored).
    #[test]
    #[ignore]
    fn open_default_output_with_silence() {
        let d = list_devices();
        println!("host {} inputs {:?} outputs {:?}", d.host, d.inputs, d.outputs);
        let mut cfg = StationConfig::default();
        cfg.source = "silence".into();
        let shared = StationShared::new(cfg.clone());
        match start_station(shared.clone(), &cfg) {
            Ok(r) => {
                std::thread::sleep(std::time::Duration::from_millis(500));
                println!("ran: {} load {:.3}", r.desc, get(&shared.meters.cpu_load));
            }
            Err(e) => println!("could not open: {e}"),
        }
    }
}
