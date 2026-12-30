//! Signal processing. Order (from the manual's signal path):
//! input gain/balance → Auto Balance → Undo (declipper + 5-band expander) → per output path:
//! phase processing → downward expander → Input AGC → Wideband AGC 1 → (WB AGC 2 pre) →
//! Solar Plexus → parametric EQ → stereo enhancer → 2..7-band AGC / compressor / limiter with
//! dry-voice detection and band mix → WB AGC 2 (post or bass-only) → WB AGC 3 →
//! FM: bass clipper → pre-emphasis → look-ahead limiter → clipper → low-pass, or
//! HD: bass clipper → treble → look-ahead limiter. FM then feeds the stereo generator and RDS.
//! Constants are listed in MECHANICS.md (found in the program, from the manual, or estimated).

use crate::meters::{put_max, set, PathMeters, StationMeters};
use crate::params::{crossovers, AgcParams, BassSlope, EqType, FmOutputMode, Patch, ProcParams, RdsConfig, StationConfig, UndoParams, Wb2Mode, MAX_BANDS, NUM_EQ, ST_BANDS, ST_SPLITS, UNDO_BANDS};
use std::f32::consts::PI;

/// FM stereo constants found in the original (see MECHANICS.md).
pub const PILOT_HZ: f32 = 19_000.0;
pub const MPX_RATE: f32 = 192_000.0;
/// Pilot phase advance per sample at the MPX rate (19000 / 192000), as stored in the original.
pub const PILOT_STEP_AT_MPX_RATE: f32 = 0.0989583;
/// Pilot cycles per RDS bit (1187.5 bit/s), found in the original.
pub const RDS_PILOT_CYCLES_PER_BIT: f32 = 16.0;
/// Control-rate decimation for slow gain stages.
const CTRL: usize = 8;
/// Make-up after the multiband sum.
const MB_MAKEUP_DB: f32 = 13.0;
/// Unity band-mix gain (CMultibandMixer: products shifted right by 8).
pub const MIX_UNITY: f32 = 256.0;
const LOOKAHEAD_MS: f32 = 2.0;
/// Corner of the bass clipper's residue low-pass stages (the program's coefficients aren't
/// traced; estimated).
const BASS_CLIP_RESIDUE_HZ: f32 = 150.0;

#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}
#[inline]
pub fn lin_to_db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}
#[inline]
pub(crate) fn pow_db(ms: f32) -> f32 {
    10.0 * ms.max(1e-12).log10()
}
/// One-pole coefficient for a time constant in ms at rate `fs`.
#[inline]
pub(crate) fn coef(ms: f32, fs: f32) -> f32 {
    (-1.0 / (ms.max(0.01) * 0.001 * fs)).exp()
}

// ---------- filters ----------

#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn set(&mut self, b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) {
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }
    fn wsc(fs: f32, f: f32) -> (f32, f32) {
        let w = 2.0 * PI * (f / fs).clamp(1e-5, 0.49);
        (w.sin(), w.cos())
    }
    pub fn lowpass(&mut self, fs: f32, f: f32, q: f32) {
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q);
        self.set((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al);
    }
    pub fn highpass(&mut self, fs: f32, f: f32, q: f32) {
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q);
        self.set((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al);
    }
    pub fn bandpass(&mut self, fs: f32, f: f32, q: f32) {
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q);
        self.set(al, 0.0, -al, 1.0 + al, -2.0 * c, 1.0 - al);
    }
    pub fn notch(&mut self, fs: f32, f: f32, q: f32) {
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q);
        self.set(1.0, -2.0 * c, 1.0, 1.0 + al, -2.0 * c, 1.0 - al);
    }
    pub fn peaking(&mut self, fs: f32, f: f32, gain_db: f32, q: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q.max(0.1));
        self.set(1.0 + al * a, -2.0 * c, 1.0 - al * a, 1.0 + al / a, -2.0 * c, 1.0 - al / a);
    }
    pub fn high_shelf(&mut self, fs: f32, f: f32, gain_db: f32, q: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q);
        let sa = 2.0 * a.sqrt() * al;
        self.set(
            a * ((a + 1.0) + (a - 1.0) * c + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - sa),
            (a + 1.0) - (a - 1.0) * c + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - sa,
        );
    }
    pub fn low_shelf(&mut self, fs: f32, f: f32, gain_db: f32, q: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let (s, c) = Self::wsc(fs, f);
        let al = s / (2.0 * q);
        let sa = 2.0 * a.sqrt() * al;
        self.set(
            a * ((a + 1.0) - (a - 1.0) * c + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - sa),
            (a + 1.0) + (a - 1.0) * c + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - sa,
        );
    }
    /// First-order section via the bilinear transform of (1 + s*tz) / (1 + s*tp).
    pub fn first_order_shelf(&mut self, fs: f32, tz: f32, tp: f32) {
        let k = 2.0 * fs;
        self.set(1.0 + k * tz, 1.0 - k * tz, 0.0, 1.0 + k * tp, 1.0 - k * tp, 0.0);
    }
    pub fn lowpass1(&mut self, fs: f32, f: f32) {
        let k = (PI * f / fs).tan();
        self.set(k, k, 0.0, 1.0 + k, k - 1.0, 0.0);
    }
    pub fn allpass1(&mut self, fs: f32, f: f32) {
        let t = (PI * f / fs).tan();
        let a = (t - 1.0) / (t + 1.0);
        self.set(a, 1.0, 0.0, 1.0, a, 0.0);
    }
    pub fn identity(&mut self) {
        self.set(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    }
    pub fn eq(&mut self, fs: f32, kind: EqType, f: f32, gain_db: f32, q: f32) {
        match kind {
            EqType::Peak => self.peaking(fs, f, gain_db, q),
            EqType::LowShelf => self.low_shelf(fs, f, gain_db, 0.707),
            EqType::HighShelf => self.high_shelf(fs, f, gain_db, 0.707),
            EqType::LowPass => self.lowpass(fs, f, q),
            EqType::HighPass => self.highpass(fs, f, q),
            EqType::BandPass => self.bandpass(fs, f, q),
            EqType::Notch => self.notch(fs, f, q),
        }
    }
    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    /// Gain in dB of this filter at frequency `f`.
    pub fn response_db(&self, fs: f32, f: f32) -> f32 {
        let w = 2.0 * PI * f / fs;
        let (c1, s1) = (w.cos(), -w.sin());
        let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = self.b1 * s1 + self.b2 * s2;
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = self.a1 * s1 + self.a2 * s2;
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).max(1e-12).log10()
    }
}

/// Stereo pair of identical filters.
#[derive(Clone, Copy, Default)]
pub struct Pair {
    pub l: Biquad,
    pub r: Biquad,
}
impl Pair {
    pub fn configure(&mut self, mut f: impl FnMut(&mut Biquad)) {
        f(&mut self.l);
        f(&mut self.r);
    }
    #[inline]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        (self.l.run(l), self.r.run(r))
    }
}

/// Linkwitz-Riley 4th-order low-pass (two Butterworth sections), stereo.
#[derive(Clone, Copy, Default)]
pub(crate) struct Lr4 {
    a: Pair,
    b: Pair,
}
impl Lr4 {
    pub(crate) fn new(fs: f32, f: f32) -> Self {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let mut s = Lr4::default();
        s.a.configure(|b| b.lowpass(fs, f, q));
        s.b.configure(|b| b.lowpass(fs, f, q));
        s
    }
    #[inline]
    pub(crate) fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let (l, r) = self.a.run(l, r);
        self.b.run(l, r)
    }
}

/// The program's soft clipper (CSoftClipper, ctor 0x1416fc740, process 0x1416fc7c0), in its
/// own fixed-point units: straight up to the knee, then y = ceiling - K / (x + offset), a
/// hyperbola that runs into the ceiling. `full_scale` is the input that maps to 1.0.
pub const SOFTCLIP_KNEE: f32 = 16000.0;
pub const SOFTCLIP_CEILING: f32 = 47148.0;
pub const SOFTCLIP_OFFSET: f32 = 14648.0;
/// 19531 x 48828, the two factors the constructor stores.
pub const SOFTCLIP_K: f32 = 19531.0 * 48828.0;
/// Estimated: the program's units taken as 16-bit samples, so 32768 is full scale (knee at
/// -6.2 dBFS, full-scale input comes out at -1.7 dBFS).
pub const SOFTCLIP_FULL_SCALE: f32 = 32768.0;
#[inline]
pub fn soft_clip(x: f32, full_scale: f32) -> f32 {
    let s = SOFTCLIP_FULL_SCALE / full_scale;
    let v = x.abs() * s;
    let y = if v <= SOFTCLIP_KNEE { v } else { SOFTCLIP_CEILING - SOFTCLIP_K / (v + SOFTCLIP_OFFSET) };
    y / s * x.signum()
}

/// K-weighted loudness meter (momentary 400 ms and short-term 3 s).
#[derive(Clone, Copy, Default)]
struct Loudness {
    k1: Pair,
    k2: Pair,
    m: f32,
    s: f32,
    cm: f32,
    cs: f32,
}
impl Loudness {
    fn new(fs: f32) -> Self {
        let mut l = Loudness { m: 1e-9, s: 1e-9, cm: coef(400.0, fs), cs: coef(3000.0, fs), ..Default::default() };
        l.k1.configure(|b| b.high_shelf(fs, 1681.97, 4.0, 0.7072));
        l.k2.configure(|b| b.highpass(fs, 38.13, 0.5003));
        l
    }
    #[inline]
    fn run(&mut self, l: f32, r: f32) {
        let (a, b) = self.k1.run(l, r);
        let (a, b) = self.k2.run(a, b);
        let e = a * a + b * b;
        self.m = self.cm * self.m + (1.0 - self.cm) * e;
        self.s = self.cs * self.s + (1.0 - self.cs) * e;
    }
    fn lufs(x: f32) -> f32 {
        -0.691 + 10.0 * x.max(1e-12).log10()
    }
}

// ---------- AGC / compressor stage ----------

/// One AGC stage (Input AGC, WB AGC 1-3) with the original's stage controls: bypass, max gain
/// (range), max G/R, ratio, attack, release, progressive release, own gate and freeze,
/// sidechain delay and a 3-band sidechain EQ on the detector.
#[derive(Clone, Default)]
struct Agc {
    sc: [Biquad; 3],
    delay: Vec<f32>,
    dpos: usize,
    ms: f32,
    gain_db: f32,
    level_db: f32,
    state: u8,
}

impl Agc {
    fn configure(&mut self, fs: f32, p: &AgcParams) {
        for (f, b) in self.sc.iter_mut().zip(p.sc_peq.iter()) {
            f.eq(fs, b.kind, b.freq, b.level_db, b.q);
        }
        let n = ((p.sc_delay_ms.max(0.0) * 0.001 * fs) as usize).max(1);
        if self.delay.len() != n {
            self.delay = vec![0.0; n];
            self.dpos = 0;
        }
    }
    #[inline]
    fn detect(&mut self, x: f32, a: f32) {
        let n = self.delay.len().max(1);
        if self.delay.is_empty() {
            self.delay = vec![0.0; 1];
        }
        self.delay[self.dpos] = x;
        self.dpos = (self.dpos + 1) % n;
        let mut d = self.delay[self.dpos];
        for f in self.sc.iter_mut() {
            d = f.run(d);
        }
        self.ms = a * self.ms + (1.0 - a) * d * d;
    }
    fn step(&mut self, want: f32, p: &AgcParams, fs_ctrl: f32, gate: bool) {
        let mut t = if want < self.gain_db { p.attack_ms } else { p.release_ms * if gate { 3.0 } else { 1.0 } };
        if want > self.gain_db {
            t /= 1.0 + (p.progressive / 10.0) * (want - self.gain_db) / 3.0;
        }
        let a = coef(t, fs_ctrl);
        self.gain_db = a * self.gain_db + (1.0 - a) * want;
    }
    /// Leveler: heads for the target at the ratio, within +range / -max G/R; slower release
    /// below the gate, no change below the freeze.
    fn update_leveler(&mut self, p: &AgcParams, fs_ctrl: f32) {
        self.level_db = pow_db(self.ms) + 3.0;
        let gate = self.level_db < p.gate_db;
        let freeze = self.level_db < p.freeze_db;
        self.state = if freeze { 2 } else if gate { 1 } else { 0 };
        if freeze {
            return;
        }
        let want = ((p.target_db - self.level_db) * (1.0 - 1.0 / p.ratio.max(1.0))).clamp(-p.max_gr_db, p.range_db);
        self.step(want, p, fs_ctrl, gate);
    }
    /// Compressor: only reduces above the threshold, at most max G/R.
    fn update_compressor(&mut self, p: &AgcParams, fs_ctrl: f32) {
        self.level_db = pow_db(self.ms) + 3.0;
        let over = self.level_db - p.target_db;
        let want = if over > 0.0 { -(over * (1.0 - 1.0 / p.ratio.max(1.0))).min(p.max_gr_db) } else { 0.0 };
        self.step(want, p, fs_ctrl, false);
    }
    fn gain(&self, p: &AgcParams) -> f32 {
        if p.bypass || !p.enable { 1.0 } else { db_to_lin(self.gain_db) }
    }
}

/// Speed coupler: +1 is faster. Times scale by 2^(-cpl/5).
#[inline]
fn speed(cpl: f32) -> f32 {
    2f32.powf(-cpl / 5.0)
}

// ---------- one output path ----------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    Fm,
    Hd,
}

#[derive(Clone, Default)]
struct BandState {
    ms: f32,
    pk: f32,
    agc_db: f32,
    exp_db: f32,
    comp_env: f32,
    comp_gr: f32,
    delay: Vec<f32>,
    dpos: usize,
    lim_env: f32,
    lim_gr: f32,
    nominal_db: f32,
    share_db: f32,
    preemph_db: f32,
}

pub struct PathOut {
    /// Flat output (FM: pre-emphasized and clipped; HD: final audio).
    pub flat: (f32, f32),
    /// Listening output (FM: de-emphasized; HD: same as flat).
    pub monitor: (f32, f32),
}

pub struct PathProcessor {
    fs: f32,
    kind: PathKind,
    p: ProcParams,
    ctl: usize,
    a_det: f32,

    rot: [Pair; 4],
    scr_split: Lr4,
    scr_ap: [Pair; 3],
    scr_pk: f32,
    scr_ms: f32,
    scr_mix: f32,
    efx_lp: Lr4,
    efx_buf: Vec<(f32, f32)>,
    efx_pos: usize,

    in_agc: Agc,
    wb1: Agc,
    wb2: Agc,
    wb3: Agc,
    wb2_split: Lr4,

    sp_lp: [Biquad; 2],
    sp_hp: Pair,
    sp_state: f32,
    sp_armed: bool,
    sp_fast: f32,
    sp_slow: f32,
    sp_wide: f32,
    sp_absavg: f32,
    sp_sub_lp: [Biquad; 2],
    sp_harm_lp: Biquad,

    eq: [Pair; NUM_EQ],
    macro_eq: [Pair; 4],

    st_split: [Lr4; ST_BANDS - 1],
    st_m: [f32; ST_BANDS],
    st_s: [f32; ST_BANDS],
    st_g: [f32; ST_BANDS],

    nb: usize,
    xo: Vec<Lr4>,
    bands: Vec<BandState>,
    macro_target: [f32; MAX_BANDS],
    macro_mix: [f32; MAX_BANDS],
    gate_time: f32,
    dv_split: [Lr4; 2],
    dv_low: f32,
    dv_mid: f32,
    dv_all: f32,
    dv_side: f32,
    dv: f32,

    ld_k: [Pair; 2],
    ld_ms: f32,
    ld_gr: f32,

    bc_lp: [Pair; 2],
    pre: Pair,
    de: Pair,
    treble: Pair,
    la_buf: Vec<(f32, f32)>,
    la_want: Vec<f32>,
    la_pos: usize,
    lim_gain: f32,
    lp: [Pair; 2],
    div_buf: Vec<((f32, f32), (f32, f32))>,
    div_pos: usize,

    loud: Loudness,
    acc_clip: f32,
    acc_bass: f32,
    acc_out_l: f32,
    acc_out_r: f32,
}

/// Long-term music spectrum model, dB per octave-wide slice at `f` (estimated): flat from
/// 60 to 250 Hz, falling 6 dB/octave below 60 Hz and 3.6 dB/octave above 250 Hz.
fn music_spectrum_db(f: f32) -> f32 {
    if f < 60.0 {
        -6.0 * (60.0 / f).log2()
    } else if f > 250.0 {
        -3.6 * (f / 250.0).log2()
    } else {
        0.0
    }
}

/// Each band's share of the wideband level in dB, from the spectrum model.
fn band_shares_db(xs: &[f32]) -> Vec<f32> {
    let mut edges = vec![20.0f32];
    edges.extend_from_slice(xs);
    edges.push(16_000.0);
    let energy = |lo: f32, hi: f32| -> f32 {
        let steps = 24;
        let (a, b) = (lo.log2(), hi.log2());
        let d = (b - a) / steps as f32;
        (0..steps).map(|i| 10f32.powf(music_spectrum_db(2f32.powf(a + (i as f32 + 0.5) * d)) / 10.0) * d).sum()
    };
    let e: Vec<f32> = edges.windows(2).map(|w| energy(w[0], w[1])).collect();
    let total: f32 = e.iter().sum();
    e.iter().map(|x| 10.0 * (x / total).log10()).collect()
}

impl PathProcessor {
    pub fn new(fs: f32, kind: PathKind, p: ProcParams) -> Self {
        let la = ((LOOKAHEAD_MS * 0.001 * fs) as usize).max(1);
        let mut s = PathProcessor {
            fs,
            kind,
            p: p.clone(),
            ctl: 0,
            a_det: coef(200.0, fs),
            rot: [Pair::default(); 4],
            scr_split: Lr4::new(fs, 800.0),
            scr_ap: [Pair::default(); 3],
            scr_pk: 0.0,
            scr_ms: 1e-9,
            scr_mix: 0.0,
            efx_lp: Lr4::new(fs, 120.0),
            efx_buf: vec![(0.0, 0.0); ((0.012 * fs) as usize).max(4)],
            efx_pos: 0,
            in_agc: Agc::default(),
            wb1: Agc::default(),
            wb2: Agc::default(),
            wb3: Agc::default(),
            wb2_split: Lr4::new(fs, 150.0),
            sp_lp: [Biquad::default(); 2],
            sp_hp: Pair::default(),
            sp_state: 1.0,
            sp_armed: false,
            sp_fast: 0.0,
            sp_slow: 0.0,
            sp_wide: 0.0,
            sp_absavg: 0.0,
            sp_sub_lp: [Biquad::default(); 2],
            sp_harm_lp: Biquad::default(),
            eq: [Pair::default(); NUM_EQ],
            macro_eq: [Pair::default(); 4],
            st_split: ST_SPLITS.map(|f| Lr4::new(fs, f)),
            st_m: [1e-9; ST_BANDS],
            st_s: [1e-9; ST_BANDS],
            st_g: [1.0; ST_BANDS],
            nb: 0,
            xo: Vec::new(),
            bands: Vec::new(),
            macro_target: [0.0; MAX_BANDS],
            macro_mix: [0.0; MAX_BANDS],
            gate_time: 0.0,
            dv_split: [Lr4::new(fs, 200.0), Lr4::new(fs, 3500.0)],
            dv_low: 1e-9,
            dv_mid: 1e-9,
            dv_all: 1e-9,
            dv_side: 1e-9,
            dv: 0.0,
            ld_k: [Pair::default(); 2],
            ld_ms: 1e-9,
            ld_gr: 0.0,
            bc_lp: [Pair::default(); 2],
            pre: Pair::default(),
            de: Pair::default(),
            treble: Pair::default(),
            la_buf: vec![(0.0, 0.0); la],
            la_want: vec![1.0; la],
            la_pos: 0,
            lim_gain: 1.0,
            lp: [Pair::default(); 2],
            div_buf: vec![((0.0, 0.0), (0.0, 0.0)); 1],
            div_pos: 0,
            loud: Loudness::new(fs),
            acc_clip: 0.0,
            acc_bass: 0.0,
            acc_out_l: 0.0,
            acc_out_r: 0.0,
        };
        for b in s.sp_sub_lp.iter_mut() {
            b.lowpass(fs, 70.0, 0.707);
        }
        s.sp_harm_lp.lowpass(fs, 300.0, 0.707);
        for st in s.bc_lp.iter_mut() {
            st.configure(|b| b.lowpass1(fs, BASS_CLIP_RESIDUE_HZ));
        }
        s.ld_k[0].configure(|b| b.high_shelf(fs, 1681.97, 4.0, 0.7072));
        s.ld_k[1].configure(|b| b.highpass(fs, 38.13, 0.5003));
        s.apply(p, true);
        s
    }

    pub fn apply(&mut self, p: ProcParams, force: bool) {
        let fs = self.fs;
        let old = std::mem::replace(&mut self.p, p);
        let p = &self.p;
        if force || old.phase_rotator != p.phase_rotator || old.phase_rot_level != p.phase_rot_level {
            let n = p.phase_rot_level.round().clamp(1.0, 4.0) as usize;
            for (i, r) in self.rot.iter_mut().enumerate() {
                r.configure(|b| if p.phase_rotator && i < n { b.allpass1(fs, 200.0) } else { b.identity() });
            }
        }
        if force {
            let f = [1500.0, 4000.0, 9000.0];
            for (ap, fr) in self.scr_ap.iter_mut().zip(f) {
                ap.configure(|b| b.allpass1(fs, fr));
            }
        }
        if force || old.input_agc != p.input_agc {
            self.in_agc.configure(fs, &p.input_agc);
        }
        if force || old.wb1 != p.wb1 {
            self.wb1.configure(fs, &p.wb1);
        }
        if force || old.wb2 != p.wb2 {
            self.wb2.configure(fs, &p.wb2);
        }
        if force || old.wb3 != p.wb3 {
            self.wb3.configure(fs, &p.wb3);
        }
        if force || old.sp_cutoff_hz != p.sp_cutoff_hz || old.sp_hpf_hz != p.sp_hpf_hz {
            for b in self.sp_lp.iter_mut() {
                b.lowpass(fs, p.sp_cutoff_hz.clamp(40.0, 300.0), 0.707);
            }
            self.sp_hp.configure(|b| b.highpass(fs, p.sp_hpf_hz.clamp(10.0, 100.0), 0.707));
        }
        if force || old.eq != p.eq {
            for (f, e) in self.eq.iter_mut().zip(p.eq.iter()) {
                f.configure(|b| if e.enabled { b.eq(fs, e.kind, e.freq, e.gain_db, e.q) } else { b.identity() });
            }
        }
        if force || old.deep_bass != p.deep_bass || old.warmth != p.warmth || old.presence != p.presence || old.brilliance != p.brilliance {
            self.macro_eq[0].configure(|b| b.low_shelf(fs, 60.0, p.deep_bass, 0.707));
            self.macro_eq[1].configure(|b| b.peaking(fs, 250.0, p.warmth, 0.8));
            self.macro_eq[2].configure(|b| b.peaking(fs, 3500.0, p.presence, 0.9));
            self.macro_eq[3].configure(|b| b.high_shelf(fs, 9000.0, p.brilliance, 0.707));
        }
        if force || old.pre_emphasis != p.pre_emphasis {
            match (self.kind, p.pre_emphasis.tau()) {
                (PathKind::Fm, Some(tau)) => {
                    // Zero at the time constant (pre-warped), pole at 21 kHz: tops out near +20 dB.
                    let k = 2.0 * fs;
                    let fz = 1.0 / (2.0 * PI * tau);
                    let tz = 1.0 / (k * (PI * fz / fs).tan());
                    let tp = 1.0 / (2.0 * PI * 21_000.0);
                    self.pre.configure(|b| b.first_order_shelf(fs, tz, tp));
                    self.de.configure(|b| b.first_order_shelf(fs, tp, tz));
                }
                _ => {
                    self.pre.configure(|b| b.identity());
                    self.de.configure(|b| b.identity());
                }
            }
        }
        if force || old.lowpass_hz != p.lowpass_hz {
            let on = p.lowpass_hz < 0.45 * fs && p.lowpass_hz < 19_900.0;
            self.lp[0].configure(|b| if on { b.lowpass(fs, p.lowpass_hz, 0.541) } else { b.identity() });
            self.lp[1].configure(|b| if on { b.lowpass(fs, p.lowpass_hz, 1.307) } else { b.identity() });
        }
        if force || old.hd_treble_db != p.hd_treble_db {
            let t = if self.kind == PathKind::Hd { p.hd_treble_db } else { 0.0 };
            self.treble.configure(|b| b.high_shelf(fs, 6000.0, t, 0.707));
        }
        if force || old.diversity_delay_ms != p.diversity_delay_ms {
            let n = ((p.diversity_delay_ms.clamp(0.0, 10_000.0) * 0.001 * fs) as usize).max(1);
            self.div_buf = vec![((0.0, 0.0), (0.0, 0.0)); n];
            self.div_pos = 0;
        }
        let nb = p.mb_bands.clamp(2, MAX_BANDS);
        if force || nb != self.nb || old.pre_emphasis != p.pre_emphasis {
            self.nb = nb;
            let xs = crossovers(nb);
            self.xo = xs.iter().map(|f| Lr4::new(fs, *f)).collect();
            self.bands = vec![BandState { ms: 1e-6, ..Default::default() }; nb];
            let mut edges = vec![30.0f32];
            edges.extend_from_slice(&xs);
            edges.push(15_000.0);
            for k in 0..nb {
                // pre-emphasis boost at 3/4 of the band (log scale) comes off the band limiter
                let f = edges[k].powf(0.25) * edges[k + 1].powf(0.75);
                self.bands[k].preemph_db = if self.kind == PathKind::Fm { self.pre.l.response_db(fs, f).max(0.0) } else { 0.0 };
            }
        }
        let shares = band_shares_db(&crossovers(self.nb));
        for k in 0..self.nb {
            self.bands[k].share_db = shares[k];
            self.bands[k].nominal_db = p.input_agc.target_db + shares[k];
            let n = (((p.bands[k].comp_sc_delay_ms + p.mb_comp_scdelay_cpl).clamp(0.0, 60.0) * 0.001 * fs) as usize) + 1;
            if self.bands[k].delay.len() != n {
                self.bands[k].delay = vec![0.0; n];
                self.bands[k].dpos = 0;
            }
        }
        // spectral balance sliders also move band targets and band mix (4+ bands)
        self.macro_target = [0.0; MAX_BANDS];
        self.macro_mix = [0.0; MAX_BANDS];
        if self.nb >= 4 {
            let n = self.nb;
            let slots = [(0usize, p.deep_bass), (1, p.warmth), ((4).min(n - 2), p.presence), (n - 1, p.brilliance)];
            for (k, v) in slots {
                self.macro_target[k] += 0.5 * v;
                self.macro_mix[k] += 0.3 * v;
            }
        }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, pm: &PathMeters) -> PathOut {
        let fs = self.fs;
        if self.p.bypass {
            let g = db_to_lin(self.p.bypass_gain_db);
            let (l, r) = (l * g, r * g);
            self.loud.run(l, r);
            self.acc_out_l = self.acc_out_l.max(l.abs());
            self.acc_out_r = self.acc_out_r.max(r.abs());
            return PathOut { flat: (l, r), monitor: (l, r) };
        }
        let (mut l, mut r) = (l, r);
        self.ctl += 1;
        let ctrl = self.ctl >= CTRL;
        if ctrl {
            self.ctl = 0;
        }
        let fs_ctrl = fs / CTRL as f32;

        // --- phase processing
        if self.p.phase_rotator {
            for rot in self.rot.iter_mut() {
                (l, r) = rot.run(l, r);
            }
        }
        if self.p.phase_scrambler {
            let lo = self.scr_split.run(l, r);
            let hi = (l - lo.0, r - lo.1);
            let mut ap = hi;
            for f in self.scr_ap.iter_mut() {
                ap = f.run(ap.0, ap.1);
            }
            let pk = hi.0.abs().max(hi.1.abs());
            self.scr_pk = if pk > self.scr_pk { pk } else { self.scr_pk * coef(100.0, fs) };
            let a = coef(50.0, fs);
            self.scr_ms = a * self.scr_ms + (1.0 - a) * 0.5 * (hi.0 * hi.0 + hi.1 * hi.1);
            if ctrl {
                let crest = self.scr_pk / self.scr_ms.sqrt().max(1e-6);
                let want = ((crest - 3.0) / 2.0).clamp(0.0, 1.0);
                let a = coef(30.0, fs_ctrl);
                self.scr_mix = a * self.scr_mix + (1.0 - a) * want;
            }
            l = lo.0 + hi.0 + self.scr_mix * (ap.0 - hi.0);
            r = lo.1 + hi.1 + self.scr_mix * (ap.1 - hi.1);
        }
        if self.p.bass_efx {
            let lo = self.efx_lp.run(l, r);
            let n = self.efx_buf.len();
            self.efx_buf[self.efx_pos] = lo;
            let d1 = self.efx_buf[(self.efx_pos + n - (n / 3).max(1)) % n];
            let d2 = self.efx_buf[(self.efx_pos + 1) % n];
            self.efx_pos = (self.efx_pos + 1) % n;
            let a = (self.p.bass_efx_level / 10.0).clamp(0.0, 1.0) * 0.6;
            let sl = lo.0 * (1.0 - a) + a * 0.5 * (d1.0 + d2.0);
            let sr = lo.1 * (1.0 - a) + a * 0.5 * (d1.1 + d2.1);
            l += sl - lo.0;
            r += sr - lo.1;
        }

        // --- WB AGC 2 before the multiband ("PostWB2-PreAGC" in the original's stage order)
        if self.p.wb2_mode == Wb2Mode::PreMultiband && self.p.wb2.enable {
            self.wb2.detect(0.5 * (l + r), coef(50.0, fs));
            if ctrl {
                self.wb2.update_compressor(&self.p.wb2, fs_ctrl);
            }
            let g = self.wb2.gain(&self.p.wb2);
            l *= g;
            r *= g;
        }

        // --- Input AGC and Wideband AGC 1
        let mono = 0.5 * (l + r);
        self.in_agc.detect(mono, self.a_det);
        let g_in = self.in_agc.gain(&self.p.input_agc);
        self.wb1.detect(mono * g_in, coef(100.0, fs));
        if ctrl {
            if self.p.input_agc.enable {
                self.in_agc.update_leveler(&self.p.input_agc, fs_ctrl);
            } else {
                self.in_agc.gain_db = 0.0;
            }
            if self.p.wb1.enable {
                self.wb1.update_leveler(&self.p.wb1, fs_ctrl);
            } else {
                self.wb1.gain_db = 0.0;
            }
        }
        let g = g_in * self.wb1.gain(&self.p.wb1);
        l *= g;
        r *= g;

        // --- Solar Plexus
        if self.p.sp_enable {
            let m = 0.5 * (l + r);
            let b = { let t = self.sp_lp[0].run(m); self.sp_lp[1].run(t) };
            let ab = b.abs();
            self.sp_fast = if ab > self.sp_fast { ab } else { self.sp_fast * coef(30.0, fs) };
            let a = coef(300.0, fs);
            self.sp_slow = a * self.sp_slow + (1.0 - a) * ab;
            self.sp_wide = a * self.sp_wide + (1.0 - a) * m.abs();
            let a2 = coef(20.0, fs);
            self.sp_absavg = a2 * self.sp_absavg + (1.0 - a2) * ab;
            let h = 0.002;
            if b < -h {
                self.sp_armed = true;
            } else if b > h && self.sp_armed {
                self.sp_armed = false;
                self.sp_state = -self.sp_state;
            }
            let sub = { let t = self.sp_sub_lp[0].run(self.sp_state * self.sp_slow); self.sp_sub_lp[1].run(t) };
            let harm = self.sp_harm_lp.run(ab - self.sp_absavg);
            let transient = ((self.sp_fast - self.sp_slow) / (self.sp_slow + 1e-4)).clamp(0.0, 2.0);
            let adapt = if self.p.sp_autosense {
                let share = self.sp_slow / (self.sp_wide + 1e-5);
                (1.0 - (share - 0.35) / 0.4).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let p = &self.p;
            let add = adapt * (0.6 * db_to_lin(p.sp_depth * 1.5) * sub + 0.25 * db_to_lin(p.sp_punch * 1.5) * transient * b + 0.5 * db_to_lin(p.sp_muscle * 1.5) * harm);
            let (al, _) = self.sp_hp.run(add, 0.0);
            l += al;
            r += al;
        }

        // --- parametric EQ and spectral balance
        if self.p.eq_enable {
            for f in self.eq.iter_mut() {
                (l, r) = f.run(l, r);
            }
        }
        for f in self.macro_eq.iter_mut() {
            (l, r) = f.run(l, r);
        }

        // --- multiband stereo enhancer: 3 bands, each with target width, max gain, max G/R,
        // attack and release, plus coupled shifts
        let mut st_gain_db = 0.0;
        if self.p.st_enable {
            let m = 0.5 * (l + r);
            let s = 0.5 * (l - r);
            let mut parts = [(0.0f32, 0.0f32); ST_BANDS];
            let mut rest = (m, s);
            for k in 0..ST_BANDS - 1 {
                let lo = self.st_split[k].run(rest.0, rest.1);
                parts[k] = lo;
                rest = (rest.0 - lo.0, rest.1 - lo.1);
            }
            parts[ST_BANDS - 1] = rest;
            let a = coef(300.0, fs);
            for k in 0..ST_BANDS {
                let (bm, bs) = parts[k];
                self.st_m[k] = a * self.st_m[k] + (1.0 - a) * bm * bm;
                self.st_s[k] = a * self.st_s[k] + (1.0 - a) * bs * bs;
            }
            if ctrl {
                let p = &self.p;
                let spd = speed(p.st_speed_cpl) * 5.0 / p.st_speed.clamp(1.0, 10.0);
                for k in 0..ST_BANDS {
                    let b = p.st_bands[k];
                    if pow_db(self.st_m[k]) > -60.0 {
                        let target = (p.st_amount / 100.0).clamp(0.0, 1.0) * ((b.target_width + p.st_width_cpl) / 100.0).clamp(0.0, 2.0) * 0.7;
                        let ratio = (self.st_s[k] / self.st_m[k]).sqrt().max(1e-3);
                        let lo = -(b.max_gr_db + p.st_maxgr_cpl).max(0.0);
                        let hi = (b.max_gain_db + p.st_maxgain_cpl).max(0.0);
                        let want = lin_to_db((target / ratio).max(1e-3)).clamp(lo, hi);
                        let cur = lin_to_db(self.st_g[k]);
                        let t = if want > cur { b.attack_ms } else { b.release_ms } * spd;
                        let a = coef(t, fs_ctrl);
                        self.st_g[k] = db_to_lin(a * cur + (1.0 - a) * want);
                    }
                }
            }
            let mut s2 = 0.0;
            for k in 0..ST_BANDS {
                s2 += self.st_g[k] * parts[k].1;
                st_gain_db += lin_to_db(self.st_g[k]) / ST_BANDS as f32;
            }
            l = m + s2;
            r = m - s2;
        }

        // --- dry voice detector (voice with nothing underneath: mid-band, mono, little bass)
        if self.p.dv_enable {
            let m = 0.5 * (l + r);
            let s = 0.5 * (l - r);
            let lo = self.dv_split[0].run(m, 0.0).0;
            let below_hi = self.dv_split[1].run(m, 0.0).0;
            let mid = below_hi - lo;
            let a = coef(200.0, fs);
            self.dv_low = a * self.dv_low + (1.0 - a) * lo * lo;
            self.dv_mid = a * self.dv_mid + (1.0 - a) * mid * mid;
            self.dv_all = a * self.dv_all + (1.0 - a) * m * m;
            self.dv_side = a * self.dv_side + (1.0 - a) * s * s;
            if ctrl {
                let sens = self.p.dv_sensitivity.clamp(1.0, 10.0) / 10.0;
                let voice = self.dv_mid / self.dv_all > 0.85 - 0.25 * sens && self.dv_low / self.dv_all < 0.05 + 0.1 * sens && self.dv_side / self.dv_all < 0.02 + 0.05 * sens && pow_db(self.dv_all) > -50.0;
                let a = coef(if voice { 150.0 } else { 400.0 }, fs_ctrl);
                self.dv = a * self.dv + (1.0 - a) * if voice { 1.0 } else { 0.0 };
            }
        } else {
            self.dv = 0.0;
        }

        // --- multiband
        let nb = self.nb;
        let mut split = [(0.0f32, 0.0f32); MAX_BANDS];
        let mut rest = (l, r);
        for k in 0..nb - 1 {
            let lo = self.xo[k].run(rest.0, rest.1);
            split[k] = lo;
            rest = (rest.0 - lo.0, rest.1 - lo.1);
        }
        split[nb - 1] = rest;
        let wide_level = self.in_agc.level_db + self.in_agc.gain_db + self.wb1.gain_db;
        let mb_freeze = wide_level < self.p.mb_freeze_db;
        if ctrl {
            if wide_level < self.p.mb_gate_db {
                self.gate_time += 1000.0 / fs_ctrl;
            } else {
                self.gate_time = 0.0;
            }
        }
        // gate only after it has persisted for the gate delay
        let mb_gate = self.gate_time >= self.p.mb_gate_delay_ms;
        let (mut sl, mut sr) = (0.0, 0.0);
        let a_band = coef(50.0, fs);
        let a_pk_rel = coef(50.0, fs);
        let lim_atk = coef(0.3, fs);
        let lim_rel = coef(40.0, fs);
        let dv = self.dv;
        let mut max_exp: f32 = 0.0;
        for k in 0..nb {
            let bp = self.p.bands[k];
            let p = &self.p;
            let drive = db_to_lin(bp.drive_db + p.mb_drive_cpl);
            let (mut bl, mut br) = (split[k].0 * drive, split[k].1 * drive);
            let st = &mut self.bands[k];
            st.ms = a_band * st.ms + (1.0 - a_band) * 0.5 * (bl * bl + br * br);
            let pk = bl.abs().max(br.abs());
            st.pk = if pk > st.pk { pk } else { st.pk * a_pk_rel };
            if ctrl {
                let rms_db = pow_db(st.ms) + 3.0;
                // peak sense: blend of RMS and (crest-corrected) peak detection
                let ps = (p.mb_peaksense / 10.0).clamp(0.0, 1.0);
                let level = rms_db + ps * (lin_to_db(st.pk) - rms_db - 6.0).max(0.0);
                // downward expander
                if p.nr_enable {
                    let thr = p.nr_threshold_db + st.share_db + bp.exp_threshold_db + p.exp_target_cpl;
                    let want = ((thr - rms_db).max(0.0)).min(p.nr_amount_db);
                    let spd = speed(p.exp_speed_cpl);
                    let t = if want > st.exp_db { bp.exp_attack_ms } else { bp.exp_release_ms } * spd;
                    let a = coef(t, fs_ctrl);
                    st.exp_db = a * st.exp_db + (1.0 - a) * want;
                } else {
                    st.exp_db = 0.0;
                }
                // AGC
                let target = st.nominal_db + bp.agc_target_db + self.macro_target[k] + p.mb_target_cpl + dv * (bp.dv_agc_target_db + p.dv_target_cpl);
                let mut ratio = p.mb_agc_ratio.max(1.0);
                if bp.agc_ratio_override > 0.0 && level > target {
                    ratio = bp.agc_ratio_override.max(1.0);
                }
                let range = p.mb_agc_range_db;
                let want = ((target - level) * (1.0 - 1.0 / ratio)).clamp(-range, range);
                if !mb_freeze {
                    let (atk, rel) = if dv > 0.5 {
                        (bp.dv_attack_ms * speed(p.dv_speed_cpl), bp.dv_release_ms * speed(p.dv_speed_cpl))
                    } else {
                        (bp.agc_attack_ms * speed(p.mb_speed_cpl), bp.agc_release_ms * speed(p.mb_speed_cpl))
                    };
                    let mut t = if want < st.agc_db { atk } else { rel * if mb_gate { 3.0 } else { 1.0 } };
                    if want > st.agc_db {
                        t /= 1.0 + (p.mb_progressive / 10.0) * (want - st.agc_db) / 3.0;
                    }
                    let a = coef(t, fs_ctrl);
                    st.agc_db = a * st.agc_db + (1.0 - a) * want;
                }
            }
            max_exp = max_exp.max(st.exp_db);
            let g = db_to_lin(st.agc_db - st.exp_db);
            bl *= g;
            br *= g;
            // compressor (detector delayed by the sidechain delay)
            if p.mb_comp_enable {
                let x = bl.abs().max(br.abs()) * db_to_lin(p.mb_comp_drive_db);
                let n = st.delay.len();
                st.delay[st.dpos] = x;
                st.dpos = (st.dpos + 1) % n;
                let xd = st.delay[st.dpos];
                let spd = speed(p.mb_comp_speed_cpl);
                let a = if xd > st.comp_env { coef(bp.comp_attack_ms * spd, fs) } else { coef(bp.comp_release_ms * spd, fs) };
                st.comp_env = a * st.comp_env + (1.0 - a) * xd;
                if ctrl {
                    let thr = st.nominal_db + bp.agc_target_db + p.mb_comp_threshold_db + 9.0;
                    let over = lin_to_db(st.comp_env) - thr;
                    let ratio = (bp.comp_ratio + p.mb_comp_ratio_cpl).max(1.0) * (1.0 - 0.5 * dv);
                    let maxgr = (bp.comp_range_db + p.mb_comp_range_cpl).max(0.0);
                    let want = if over > 0.0 { (over * (1.0 - 1.0 / ratio.max(1.0))).min(maxgr) } else { 0.0 };
                    let prog = (bp.comp_progressive + p.mb_comp_prog_cpl).clamp(0.0, 10.0);
                    // progressive release: return faster the deeper the compression
                    st.comp_gr = if want < st.comp_gr { st.comp_gr - (st.comp_gr - want) * (prog / 10.0) * 0.5 } else { want };
                    st.comp_gr = st.comp_gr.max(want);
                }
                let g = db_to_lin(-st.comp_gr);
                bl *= g;
                br *= g;
            } else {
                st.comp_gr = 0.0;
            }
            // limiter: ceiling = full scale after make-up, less this band's pre-emphasis boost
            if p.mb_limiters {
                let thr_db = -MB_MAKEUP_DB - 1.0 - st.preemph_db + bp.lim_threshold_db + p.mb_lim_cpl + dv * (bp.dv_lim_offset_db + p.dv_lim_cpl);
                let thr = db_to_lin(thr_db);
                let y = bl.abs().max(br.abs());
                let a = if y > st.lim_env { lim_atk } else { lim_rel };
                st.lim_env = a * st.lim_env + (1.0 - a) * y;
                let lg = if st.lim_env > thr { thr / st.lim_env } else { 1.0 };
                bl *= lg;
                br *= lg;
                if ctrl {
                    st.lim_gr = -lin_to_db(lg);
                }
            } else {
                st.lim_gr = 0.0;
            }
            // band mix gains are integers over 256 (CMultibandMixer, fn 0x1416fc650)
            let mix = (db_to_lin(bp.mix_db + self.macro_mix[k] + p.mb_mix_cpl) * MIX_UNITY).round() / MIX_UNITY;
            sl += bl * mix;
            sr += br * mix;
        }
        let mk = db_to_lin(MB_MAKEUP_DB);
        l = sl * mk;
        r = sr * mk;

        // --- WB AGC 2 (post / bass only) and WB AGC 3
        match self.p.wb2_mode {
            Wb2Mode::PostMultiband if self.p.wb2.enable => {
                self.wb2.detect(0.5 * (l + r), coef(50.0, fs));
                if ctrl {
                    self.wb2.update_compressor(&self.p.wb2, fs_ctrl);
                }
                let g = self.wb2.gain(&self.p.wb2);
                l *= g;
                r *= g;
            }
            Wb2Mode::BassOnly if self.p.wb2.enable => {
                let lo = self.wb2_split.run(l, r);
                self.wb2.detect(0.5 * (lo.0 + lo.1), coef(50.0, fs));
                if ctrl {
                    self.wb2.update_compressor(&self.p.wb2, fs_ctrl);
                }
                let g = self.wb2.gain(&self.p.wb2);
                l += lo.0 * (g - 1.0);
                r += lo.1 * (g - 1.0);
            }
            Wb2Mode::PreMultiband => {}
            _ => self.wb2.gain_db = 0.0,
        }
        if self.p.wb3.enable {
            self.wb3.detect(0.5 * (l + r), coef(50.0, fs));
            if ctrl {
                self.wb3.update_compressor(&self.p.wb3, fs_ctrl);
            }
            let g = self.wb3.gain(&self.p.wb3);
            l *= g;
            r *= g;
        } else {
            self.wb3.gain_db = 0.0;
        }

        // --- loudness limiter (BS.1770): slow turn-down above the threshold
        if self.p.ld_lim_enable {
            let (a1, b1) = self.ld_k[0].run(l, r);
            let (a2, b2) = self.ld_k[1].run(a1, b1);
            let c = coef(self.p.ld_lim_integration_s.clamp(1.0, 60.0) * 1000.0, fs);
            self.ld_ms = c * self.ld_ms + (1.0 - c) * (a2 * a2 + b2 * b2);
            if ctrl {
                let lufs = -0.691 + pow_db(self.ld_ms) - self.ld_gr;
                let want = (lufs - self.p.ld_lim_threshold_lufs).max(0.0);
                let a = coef(if want > self.ld_gr { 500.0 } else { 2000.0 }, fs_ctrl);
                self.ld_gr = a * self.ld_gr + (1.0 - a) * want;
            }
            let g = db_to_lin(-self.ld_gr);
            l *= g;
            r *= g;
        } else {
            self.ld_gr = 0.0;
        }

        // --- bass clipper, as the program does it (CBassClipper, 0x1416fd3d0): take the
        // clipped-off residue clamp(x, +-thr) - x, low-pass it through cascaded one-pole stages
        // (0x1416fd6c0 / 0x1416fdba0; the slope picks the routine) and add it back, so only the
        // low-frequency part of the peaks is taken off.
        if self.p.bass_clip_enable {
            let thr = db_to_lin(self.p.bass_clip_db);
            let res = (l.clamp(-thr, thr) - l, r.clamp(-thr, thr) - r);
            let s1 = self.bc_lp[0].run(res.0, res.1);
            let s2 = self.bc_lp[1].run(s1.0, s1.1);
            let rf = match self.p.bass_clip_slope {
                BassSlope::One => s1,
                BassSlope::Two => s2,
                BassSlope::OnePlusTwo => (0.5 * (s1.0 + s2.0), 0.5 * (s1.1 + s2.1)),
            };
            // meter: how far the peaks went past the threshold
            let before = l.abs().max(r.abs());
            if before > thr {
                self.acc_bass = self.acc_bass.max(lin_to_db(before) - lin_to_db(thr));
            }
            l += rf.0;
            r += rf.1;
        }

        // --- final
        let out;
        match self.kind {
            PathKind::Fm => {
                (l, r) = self.pre.run(l, r);
                (l, r) = self.limit(l, r, -0.5);
                let cd = db_to_lin(self.p.final_clip_drive_db);
                l *= cd;
                r *= cd;
                let over = l.abs().max(r.abs());
                if over > 1.0 {
                    self.acc_clip = self.acc_clip.max(lin_to_db(over));
                }
                // the program's soft clipper rounds the peaks, then a hard clip at full scale
                l = soft_clip(l, 1.0);
                r = soft_clip(r, 1.0);
                l = l.clamp(-1.0, 1.0);
                r = r.clamp(-1.0, 1.0);
                for f in self.lp.iter_mut() {
                    (l, r) = f.run(l, r);
                }
                let flat = (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0));
                let mon = self.de.run(flat.0, flat.1);
                out = PathOut { flat, monitor: mon };
            }
            PathKind::Hd => {
                (l, r) = self.treble.run(l, r);
                (l, r) = self.limit(l, r, -1.0);
                for f in self.lp.iter_mut() {
                    (l, r) = f.run(l, r);
                }
                let flat = (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0));
                out = PathOut { flat, monitor: flat };
            }
        }
        // diversity delay
        let n = self.div_buf.len();
        let out = if n > 1 {
            let d = self.div_buf[self.div_pos];
            self.div_buf[self.div_pos] = (out.flat, out.monitor);
            self.div_pos = (self.div_pos + 1) % n;
            PathOut { flat: d.0, monitor: d.1 }
        } else {
            out
        };
        self.loud.run(out.monitor.0, out.monitor.1);
        self.acc_out_l = self.acc_out_l.max(out.monitor.0.abs());
        self.acc_out_r = self.acc_out_r.max(out.monitor.1.abs());

        if ctrl {
            set(&pm.input_agc_db, if self.p.input_agc.enable && !self.p.input_agc.bypass { self.in_agc.gain_db } else { 0.0 });
            set(&pm.wb1_db, if self.p.wb1.enable && !self.p.wb1.bypass { self.wb1.gain_db } else { 0.0 });
            set(&pm.nr_db, max_exp);
            set(&pm.gate, self.in_agc.state as f32);
            set(&pm.mb_gate, if dv > 0.5 { 3.0 } else if mb_freeze { 2.0 } else if mb_gate { 1.0 } else { 0.0 });
            set(&pm.stereo_db, st_gain_db);
            set(&pm.bands, self.nb as f32);
            for k in 0..MAX_BANDS {
                let (a, c, li, e) = if k < self.nb { (self.bands[k].agc_db, self.bands[k].comp_gr, self.bands[k].lim_gr, self.bands[k].exp_db) } else { (0.0, 0.0, 0.0, 0.0) };
                set(&pm.band_agc_db[k], a);
                set(&pm.band_comp_db[k], c);
                set(&pm.band_lim_db[k], li);
                set(&pm.band_exp_db[k], e);
            }
            set(&pm.wb2_db, self.wb2.gain_db);
            set(&pm.wb3_db, self.wb3.gain_db);
            set(&pm.final_lim_db, -lin_to_db(self.lim_gain));
            set(&pm.ld_lim_db, self.ld_gr);
            set(&pm.dry_voice, dv);
        }
        out
    }

    /// Look-ahead limiter: the gain for the loudest sample still in the window is in place
    /// before that sample leaves, so nothing overshoots the ceiling.
    #[inline]
    fn limit(&mut self, l: f32, r: f32, ceiling_db: f32) -> (f32, f32) {
        let ld = db_to_lin(self.p.final_lim_drive_db);
        let (l, r) = (l * ld, r * ld);
        let thr = db_to_lin(ceiling_db);
        let n = self.la_buf.len();
        let (dl, dr) = self.la_buf[self.la_pos];
        self.la_buf[self.la_pos] = (l, r);
        let peak = l.abs().max(r.abs());
        self.la_want[self.la_pos] = if peak > thr { thr / peak } else { 1.0 };
        self.la_pos = (self.la_pos + 1) % n;
        let want = self.la_want.iter().cloned().fold(1.0f32, f32::min);
        if want < self.lim_gain {
            self.lim_gain = want;
        } else {
            let a = coef(60.0, self.fs);
            self.lim_gain = a * self.lim_gain + (1.0 - a) * want;
        }
        (dl * self.lim_gain, dr * self.lim_gain)
    }

    fn publish(&mut self, pm: &PathMeters) {
        put_max(&pm.out_l, self.acc_out_l);
        put_max(&pm.out_r, self.acc_out_r);
        put_max(&pm.clip_db, self.acc_clip);
        put_max(&pm.bass_clip_db, self.acc_bass);
        self.acc_out_l = 0.0;
        self.acc_out_r = 0.0;
        self.acc_clip = 0.0;
        self.acc_bass = 0.0;
        set(&pm.lufs_m, Loudness::lufs(self.loud.m));
        set(&pm.lufs_s, Loudness::lufs(self.loud.s));
    }
}

// ---------- Undo: declipper + 5-band expander ----------

const UNDO_XO: [f32; UNDO_BANDS - 1] = [42.0, 211.0, 993.0, 4886.0];
const DECLIP_DELAY: usize = 96;

pub struct Undo {
    fs: f32,
    p: UndoParams,
    // declipper (per channel delay line)
    buf: [Vec<f32>; 2],
    pos: usize,
    run_len: [usize; 2],
    peak: [f32; 2],
    // expander
    xo: [Lr4; UNDO_BANDS - 1],
    rms: [f32; UNDO_BANDS],
    pkdet: [f32; UNDO_BANDS],
    wb_pk: f32,
    gain_db: [f32; UNDO_BANDS],
    ratio: [f32; UNDO_BANDS],
    ctl: usize,
    acc_declip: f32,
}

impl Undo {
    pub fn new(fs: f32, p: UndoParams) -> Self {
        Undo {
            fs,
            p,
            buf: [vec![0.0; DECLIP_DELAY], vec![0.0; DECLIP_DELAY]],
            pos: 0,
            run_len: [0; 2],
            peak: [0.0; 2],
            xo: UNDO_XO.map(|f| Lr4::new(fs, f)),
            rms: [1e-9; UNDO_BANDS],
            pkdet: [1e-6; UNDO_BANDS],
            wb_pk: 1e-6,
            gain_db: [0.0; UNDO_BANDS],
            ratio: [1.0; UNDO_BANDS],
            ctl: 0,
            acc_declip: 0.0,
        }
    }
    pub fn apply(&mut self, p: UndoParams) {
        self.p = p;
    }

    /// Rebuilds flat-topped (clipped) runs in the delay line as a gentle bulge.
    fn declip_channel(&mut self, ch: usize, x: f32) -> f32 {
        let n = DECLIP_DELAY;
        let pk = &mut self.peak[ch];
        *pk = if x.abs() > *pk { x.abs() } else { *pk * coef(2000.0, self.fs) };
        let near = x.abs() >= 0.985 * *pk && *pk > 0.05;
        let prev = self.buf[ch][(self.pos + n - 1) % n];
        let flat = near && (x - prev).abs() < 0.004 * *pk && x.signum() == prev.signum();
        if flat && self.run_len[ch] < n - 4 {
            self.run_len[ch] += 1;
        } else if self.run_len[ch] >= 2 {
            // patch the finished run: parabola above the flat top
            let len = self.run_len[ch] + 1;
            let level = (self.p.declip_level / 10.0).clamp(0.0, 1.0);
            let height = level * 0.35 * (len as f32 / 12.0).min(1.0);
            for i in 0..len {
                let idx = (self.pos + n - len + i) % n;
                let t = (i as f32 + 0.5) / len as f32;
                let bulge = 1.0 + height * 4.0 * t * (1.0 - t);
                self.buf[ch][idx] *= bulge;
            }
            self.acc_declip = self.acc_declip.max(lin_to_db(1.0 + height));
            self.run_len[ch] = 0;
        } else {
            self.run_len[ch] = 0;
        }
        let out = self.buf[ch][self.pos];
        self.buf[ch][self.pos] = x;
        out
    }

    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if !self.p.power {
            return (l, r);
        }
        let (mut l, mut r) = (l, r);
        let active = !self.p.bypass;
        if self.p.declip_enable && active {
            l = self.declip_channel(0, l);
            r = self.declip_channel(1, r);
            self.pos = (self.pos + 1) % DECLIP_DELAY;
        }
        // expander always measures (so meters work when bypassed)
        let mut split = [(0.0f32, 0.0f32); UNDO_BANDS];
        let mut rest = (l, r);
        for k in 0..UNDO_BANDS - 1 {
            let lo = self.xo[k].run(rest.0, rest.1);
            split[k] = lo;
            rest = (rest.0 - lo.0, rest.1 - lo.1);
        }
        split[UNDO_BANDS - 1] = rest;
        let fs = self.fs;
        let a_rms = coef(10.0, fs);
        let wpk = l.abs().max(r.abs());
        self.wb_pk = if wpk > self.wb_pk { wpk } else { self.wb_pk * coef(500.0, fs) };
        for k in 0..UNDO_BANDS {
            let (bl, br) = split[k];
            let e = 0.5 * (bl * bl + br * br);
            self.rms[k] = a_rms * self.rms[k] + (1.0 - a_rms) * e;
            let pk = bl.abs().max(br.abs());
            let a = if pk > self.pkdet[k] { coef(self.p.peak_attack_ms[k], fs) } else { coef(self.p.peak_release_ms[k], fs) };
            self.pkdet[k] = a * self.pkdet[k] + (1.0 - a) * pk;
        }
        self.ctl += 1;
        if self.ctl >= CTRL {
            self.ctl = 0;
            let fsc = fs / CTRL as f32;
            // density = crest factor per detector band, then the weighting matrix
            let mut crest = [0.0f32; UNDO_BANDS];
            for k in 0..UNDO_BANDS {
                crest[k] = lin_to_db(self.pkdet[k]) - pow_db(self.rms[k]);
            }
            for k in 0..UNDO_BANDS {
                let row = &self.p.weights[k];
                let wsum: f32 = row.iter().sum::<f32>().max(1e-3);
                let dens: f32 = row.iter().zip(crest.iter()).map(|(w, c)| w * c).sum::<f32>() / wsum;
                // low crest (squashed) → more ratio
                let start = self.p.exp_start_db[k];
                let width = self.p.transition_db[k].max(0.5);
                let t = ((start - dens) / width).clamp(0.0, 1.0);
                let want_ratio = self.p.min_ratio[k] + t * (self.p.max_ratio[k] - self.p.min_ratio[k]);
                let ar = 1.0 - (self.p.ratio_attack.clamp(1.0, 100.0) / 100.0) * 0.99;
                self.ratio[k] = ar * self.ratio[k] + (1.0 - ar) * want_ratio;
                let thr = (lin_to_db(self.pkdet[k]) + self.p.rel_threshold_db[k]).max(lin_to_db(self.wb_pk) + self.p.wb_distance_db[k] + self.p.rel_threshold_db[k]);
                let level = pow_db(self.rms[k]) + 3.0;
                let want = ((level - thr) * (self.ratio[k] - 1.0)).clamp(-24.0, self.p.max_gain_db[k]);
                let enabled = self.p.exp_enable && active;
                let want = if enabled { want } else { 0.0 };
                let t = if want > self.gain_db[k] { self.p.exp_attack_ms[k] } else { self.p.exp_release_ms[k] };
                let a = coef(t, fsc);
                self.gain_db[k] = a * self.gain_db[k] + (1.0 - a) * want;
            }
        }
        if self.p.exp_enable && active {
            let (mut ol, mut or) = (0.0, 0.0);
            for k in 0..UNDO_BANDS {
                let g = db_to_lin(self.gain_db[k]);
                ol += split[k].0 * g;
                or += split[k].1 * g;
            }
            (ol, or)
        } else {
            (l, r)
        }
    }
}

// ---------- Auto Balance ----------

/// Auto Balance, after the program's control loop (fn 0x141721bc0): every 500-sample block
/// it compares left and right BS.1770 loudness (integration = the chosen time).
/// Balance: active only while both channels are above -50 LUFS; an engage factor rises 0.01
/// per block (falls 0.005 otherwise) between 0 and 1; correction = (L - R) x factor, limited
/// to the range (default 6 dB), applied as -half to the louder side and +half to the other.
/// Channel loss: while the louder channel is above -40 LUFS, a channel more than 18 dB below
/// the other counts up; it resets once the gap is under 12 dB. After the timeout
/// (3/10/30/60 s) the missing channel is replaced by the other.
pub const AB_BLOCK: usize = 500;
pub const AB_GATE_LUFS: f32 = -50.0;
pub const AB_LOSS_ACTIVE_LUFS: f32 = -40.0;
pub const AB_LOSS_ON_DB: f32 = 18.0;
pub const AB_LOSS_OFF_DB: f32 = 12.0;
pub const AB_ENGAGE_STEP: f32 = 0.01;
pub const AB_RELEASE_STEP: f32 = 0.005;

struct AutoBalance {
    kl: [Biquad; 2],
    kr: [Biquad; 2],
    el: f32,
    er: f32,
    count: usize,
    engage: f32,
    bal_db: f32,
    gl: f32,
    gr: f32,
    loss_l: usize,
    loss_r: usize,
    gain_db: f32,
}

impl AutoBalance {
    fn new(fs: f32) -> Self {
        let mut k = [Biquad::default(); 2];
        k[0].high_shelf(fs, 1681.97, 4.0, 0.7072);
        k[1].highpass(fs, 38.13, 0.5003);
        AutoBalance { kl: k, kr: k, el: 1e-9, er: 1e-9, count: 0, engage: 0.0, bal_db: 0.0, gl: 1.0, gr: 1.0, loss_l: 0, loss_r: 0, gain_db: 0.0 }
    }
    fn process(&mut self, l: f32, r: f32, c: &StationConfig, fs: f32) -> (f32, f32) {
        if !c.ab_enable && c.channel_loss_s <= 0.0 {
            self.gain_db = 0.0;
            return (l, r);
        }
        let a = coef(c.ab_integration_s.max(1.0) * 1000.0, fs);
        let xl = { let t = self.kl[0].run(l); self.kl[1].run(t) };
        let xr = { let t = self.kr[0].run(r); self.kr[1].run(t) };
        self.el = a * self.el + (1.0 - a) * 2.0 * xl * xl;
        self.er = a * self.er + (1.0 - a) * 2.0 * xr * xr;
        self.count += 1;
        if self.count >= AB_BLOCK {
            self.count = 0;
            let lu = -0.691 + pow_db(self.el);
            let ru = -0.691 + pow_db(self.er);
            // channel loss with 18/12 dB hysteresis
            if lu.max(ru) > AB_LOSS_ACTIVE_LUFS {
                let d = lu - ru;
                if d > AB_LOSS_ON_DB { self.loss_r += AB_BLOCK } else if d < AB_LOSS_OFF_DB { self.loss_r = 0 }
                if -d > AB_LOSS_ON_DB { self.loss_l += AB_BLOCK } else if -d < AB_LOSS_OFF_DB { self.loss_l = 0 }
            }
            // balance
            if lu >= AB_GATE_LUFS && ru >= AB_GATE_LUFS {
                self.engage = (self.engage + AB_ENGAGE_STEP).min(1.0);
            } else {
                self.engage = (self.engage - AB_RELEASE_STEP).max(0.0);
            }
            self.bal_db = if c.ab_enable { ((lu - ru) * self.engage).clamp(-c.ab_range_db, c.ab_range_db) } else { 0.0 };
            self.gl = 10f32.powf(0.05 * (-0.5 * self.bal_db));
            self.gr = 10f32.powf(0.05 * (0.5 * self.bal_db));
            self.gain_db = -0.5 * self.bal_db;
        }
        let (mut l, mut r) = (l * self.gl, r * self.gr);
        if c.channel_loss_s > 0.0 {
            let limit = (c.channel_loss_s * fs) as usize;
            if self.loss_l > limit {
                l = r;
            } else if self.loss_r > limit {
                r = l;
            }
        }
        (l, r)
    }
}

// ---------- RDS encoder ----------

const RDS_POLY: u32 = 0x5B9;
const OFF_A: u16 = 0x0FC;
const OFF_B: u16 = 0x198;
const OFF_C: u16 = 0x168;
const OFF_D: u16 = 0x1B4;

/// 10-bit RDS checkword for a 16-bit block (generator x^10+x^8+x^7+x^5+x^4+x^3+1).
pub fn rds_crc(block: u16) -> u16 {
    let mut reg: u32 = (block as u32) << 10;
    for i in (10..26).rev() {
        if reg & (1 << i) != 0 {
            reg ^= RDS_POLY << (i - 10);
        }
    }
    (reg & 0x3FF) as u16
}

pub struct RdsEncoder {
    cfg: RdsConfig,
    bits: Vec<u8>,
    bit_idx: usize,
    group_no: usize,
    rt_seg: usize,
    ab: bool,
    bit_phase: f32,
    diff: u8,
    symbol: f32,
}

impl RdsEncoder {
    pub fn new(fs: f32, cfg: RdsConfig) -> Self {
        let _ = fs;
        RdsEncoder { cfg, bits: Vec::new(), bit_idx: 0, group_no: 0, rt_seg: 0, ab: false, bit_phase: 0.0, diff: 0, symbol: 1.0 }
    }
    pub fn set(&mut self, cfg: RdsConfig) {
        if cfg.rt != self.cfg.rt {
            self.ab = !self.ab;
            self.rt_seg = 0;
        }
        self.cfg = cfg;
    }
    fn push_block(&mut self, data: u16, offset: u16) {
        let check = rds_crc(data) ^ offset;
        for i in (0..16).rev() {
            self.bits.push(((data >> i) & 1) as u8);
        }
        for i in (0..10).rev() {
            self.bits.push(((check >> i) & 1) as u8);
        }
    }
    fn next_group(&mut self) {
        self.bits.clear();
        self.bit_idx = 0;
        let c = &self.cfg;
        let pi = u16::from_str_radix(c.pi.trim(), 16).unwrap_or(0xC201);
        let pty = (c.pty.min(31)) as u16;
        let tp = c.tp as u16;
        let slot = self.group_no % 6;
        self.group_no += 1;
        let ps: Vec<u8> = format!("{:<8}", c.ps.chars().take(8).collect::<String>()).bytes().map(|b| if b.is_ascii() { b } else { b'?' }).collect();
        if slot < 4 {
            // 0A: PS name, 2 characters per group
            let seg = slot as u16;
            let di = if seg == 3 { 1 } else { 0 }; // stereo flag
            let b = (tp << 10) | (pty << 5) | ((c.ta as u16) << 4) | ((c.music as u16) << 3) | (di << 2) | seg;
            let d = ((ps[2 * slot] as u16) << 8) | ps[2 * slot + 1] as u16;
            self.push_block(pi, OFF_A);
            self.push_block(b, OFF_B);
            self.push_block(0xE0CD, OFF_C); // "no alternative frequencies"
            self.push_block(d, OFF_D);
        } else {
            // 2A: RadioText, 4 characters per group, ended with a carriage return
            let mut rt: Vec<u8> = c.rt.chars().take(64).map(|ch| if ch.is_ascii() { ch as u8 } else { b'?' }).collect();
            if rt.len() < 64 {
                rt.push(b'\r');
            }
            while rt.len() % 4 != 0 {
                rt.push(b' ');
            }
            let segs = (rt.len() / 4).max(1);
            let seg = self.rt_seg % segs;
            self.rt_seg = (seg + 1) % segs;
            let b = (2u16 << 12) | (tp << 10) | (pty << 5) | ((self.ab as u16) << 4) | seg as u16;
            let i = seg * 4;
            self.push_block(pi, OFF_A);
            self.push_block(b, OFF_B);
            self.push_block(((rt[i] as u16) << 8) | rt[i + 1] as u16, OFF_C);
            self.push_block(((rt[i + 2] as u16) << 8) | rt[i + 3] as u16, OFF_D);
        }
    }
    /// One baseband sample: differential bi-phase symbols, band-limited. `step` is the bit
    /// clock advance per sample (16 pilot cycles per bit).
    pub fn baseband(&mut self, step: f32) -> f32 {
        self.bit_phase += step;
        if self.bit_phase >= 1.0 {
            self.bit_phase -= 1.0;
            if self.bit_idx >= self.bits.len() {
                self.next_group();
            }
            let b = self.bits[self.bit_idx];
            self.bit_idx += 1;
            self.diff ^= b;
            self.symbol = if self.diff == 1 { 1.0 } else { -1.0 };
        }
        // bi-phase symbol as in fn 0x140007af0: one sine cycle per bit, times the
        // differentially coded bit (2*bit - 1)
        (2.0 * PI * self.bit_phase).sin() * self.symbol
    }
}

// ---------- test programme ----------

/// Built-in test programme so the processor can be heard and seen without an input device.
pub struct TestProgram {
    fs: f32,
    t: u64,
    seed: u32,
    hp: Biquad,
    phases: [f32; 8],
}

impl TestProgram {
    pub fn new(fs: f32) -> Self {
        let mut hp = Biquad::default();
        hp.highpass(fs, 6000.0, 0.7);
        TestProgram { fs, t: 0, seed: 0x1234_5678, hp, phases: [0.0; 8] }
    }
    fn noise(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
    /// A 16-second loop: normal, quiet and hot passages so the AGC and meters have work.
    pub fn next(&mut self) -> (f32, f32) {
        let fs = self.fs;
        let t = self.t as f32 / fs;
        self.t += 1;
        let bar = (t / 2.0) as usize;
        let section = (t / 16.0).fract() * 16.0;
        let level = if section < 6.0 {
            0.5
        } else if section < 10.0 {
            0.08
        } else if section < 13.0 {
            0.9
        } else {
            0.3
        };
        let roots = [110.0, 87.31, 130.81, 98.0];
        let root = roots[bar % 4];
        let chord = [1.0, 1.26, 1.5, 2.0];
        let mut tone = 0.0;
        for (i, m) in chord.iter().enumerate() {
            let f = root * m * 2.0;
            self.phases[i] = (self.phases[i] + f / fs).fract();
            let p = self.phases[i] * 2.0 * PI;
            tone += p.sin() * 0.25 + (2.0 * p).sin() * 0.08 + (3.0 * p).sin() * 0.04;
        }
        let beat = (t * 2.0).fract();
        let kick_env = (-beat * 18.0).exp();
        self.phases[5] = (self.phases[5] + (50.0 + 90.0 * kick_env) / fs).fract();
        let kick = (self.phases[5] * 2.0 * PI).sin() * kick_env * 0.9;
        let hat_phase = (t * 4.0 + 0.5).fract();
        let n = self.noise();
        let hat = self.hp.run(n) * (-hat_phase * 40.0).exp() * 0.2;
        self.phases[6] = (self.phases[6] + root / 2.0 / fs).fract();
        let bass = (self.phases[6] * 2.0 * PI).sin() * 0.35 * (0.6 + 0.4 * (-beat * 4.0).exp());
        let m = (tone * 0.6 + kick + bass) * level;
        let pan = (t * 0.3).sin() * 0.3;
        let l = m * (1.0 - pan) + hat * level * (1.0 + pan);
        let r = m * (1.0 + pan) + hat * level * (1.0 - pan);
        (l * 0.7, r * 0.7)
    }
}

// ---------- a whole station ----------

pub struct StationOut {
    /// What goes to the FM output device (audio or MPX).
    pub fm: (f32, f32),
    /// The composite at full scale = 100 % modulation (None below 192 kHz or without the
    /// stereo generator); this is what MPX over network sends.
    pub mpx: Option<f32>,
    /// HD output A.
    pub hd: (f32, f32),
    /// HD output B and Streaming.
    pub extra: [(f32, f32); 2],
    /// Client Audio (monitor) feed from the chosen patch point.
    pub monitor: (f32, f32),
}


pub struct StationDsp {
    fs: f32,
    cfg: StationConfig,
    ab: AutoBalance,
    undo: Undo,
    fm: PathProcessor,
    hd: PathProcessor,
    extra: [PathProcessor; 2],
    /// Stereo generator, MPX processing and RDS: the FM composite.
    mpx: crate::mpx::MpxGenerator,
    /// Audience-measurement watermark encoder slot (empty: audio passes unchanged).
    pub watermark: crate::watermark::WatermarkSlot,
    in_loud: Loudness,
    acc_in_l: f32,
    acc_in_r: f32,
    frames: usize,
}

impl StationDsp {
    pub fn new(fs: f32, cfg: StationConfig) -> Self {
        StationDsp {
            fs,
            ab: AutoBalance::new(fs),
            undo: Undo::new(fs, cfg.undo.clone()),
            fm: PathProcessor::new(fs, PathKind::Fm, cfg.fm.clone()),
            hd: PathProcessor::new(fs, PathKind::Hd, cfg.hd.clone()),
            extra: [PathProcessor::new(fs, PathKind::Hd, cfg.extra[0].params.clone()), PathProcessor::new(fs, PathKind::Hd, cfg.extra[1].params.clone())],
            watermark: crate::watermark::WatermarkSlot::new(fs),
            in_loud: Loudness::new(fs),
            mpx: crate::mpx::MpxGenerator::new(fs, &cfg),
            acc_in_l: 0.0,
            acc_in_r: 0.0,
            frames: 0,
            cfg,
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.fs
    }

    pub fn apply(&mut self, cfg: StationConfig) {
        if cfg.fm != self.cfg.fm {
            self.fm.apply(cfg.fm.clone(), false);
        }
        if cfg.hd != self.cfg.hd {
            self.hd.apply(cfg.hd.clone(), false);
        }
        for i in 0..2 {
            if cfg.extra[i].params != self.cfg.extra[i].params {
                self.extra[i].apply(cfg.extra[i].params.clone(), false);
            }
        }
        if cfg.undo != self.cfg.undo {
            self.undo.apply(cfg.undo.clone());
        }
        self.mpx.apply(&self.cfg, &cfg);
        self.cfg = cfg;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, m: &StationMeters) -> StationOut {
        let c = &self.cfg;
        let gl = db_to_lin(c.input_gain_db - 0.5 * c.input_balance_db);
        let gr = db_to_lin(c.input_gain_db + 0.5 * c.input_balance_db);
        let (l, r) = (l * gl, r * gr);
        let input = (l, r);
        self.acc_in_l = self.acc_in_l.max(l.abs());
        self.acc_in_r = self.acc_in_r.max(r.abs());
        self.in_loud.run(l, r);
        let (l, r) = self.ab.process(l, r, c, self.fs);
        let c = &self.cfg;
        let (l, r) = if c.undo_core { self.undo.process(l, r) } else { (l, r) };
        // watermark encoder (if one is installed) ahead of every processing path
        let (l, r) = self.watermark.process(l, r);
        let c = &self.cfg;
        let post_undo = (l, r);

        let mut fm_out = (0.0, 0.0);
        let mut fm_mon = (0.0, 0.0);
        let mut mpx_out = None;
        if c.fm_core {
            let o = self.fm.process(l, r, &m.fm);
            fm_mon = o.monitor;
            let og = db_to_lin(c.fm_output_level_db);
            let (pl, pr) = o.flat;
            // stereo generator, MPX processing and RDS (see mpx.rs)
            if let Some(x) = self.mpx.process(c, pl, pr) {
                mpx_out = Some(x);
                if c.fm_output_mode == FmOutputMode::Mpx {
                    fm_out = (x * og, x * og);
                }
            }
            if c.fm_output_mode != FmOutputMode::Mpx || self.fs < MPX_RATE * 0.99 {
                let src = if c.fm_output_mode == FmOutputMode::Monitor { o.monitor } else { o.flat };
                fm_out = (src.0 * og, src.1 * og);
            }
        }
        let mut hd_out = (0.0, 0.0);
        if c.hd_core {
            let o = self.hd.process(l, r, &m.hd);
            let og = db_to_lin(c.hd_output_level_db);
            hd_out = (o.flat.0 * og, o.flat.1 * og);
        }
        let mut extra = [(0.0, 0.0); 2];
        for i in 0..2 {
            if self.cfg.extra[i].enabled {
                let o = self.extra[i].process(l, r, &m.extra[i]);
                let og = db_to_lin(self.cfg.extra[i].level_db);
                extra[i] = (o.flat.0 * og, o.flat.1 * og);
            }
        }
        let c = &self.cfg;
        let monitor = if c.monitor_on {
            let src = match c.monitor_patch {
                Patch::Input => input,
                Patch::PostUndo => post_undo,
                Patch::Fm => fm_mon,
                Patch::HdA => hd_out,
                Patch::HdB => extra[0],
                Patch::Streaming => extra[1],
            };
            let g = db_to_lin(c.monitor_volume_db);
            (src.0 * g, src.1 * g)
        } else {
            (0.0, 0.0)
        };
        self.frames += 1;
        StationOut { fm: fm_out, mpx: mpx_out, hd: hd_out, extra, monitor }
    }

    /// Publish block meters (call once per audio block).
    pub fn publish(&mut self, m: &StationMeters, secs: f32) {
        put_max(&m.in_l, self.acc_in_l);
        put_max(&m.in_r, self.acc_in_r);
        put_max(&m.declip_db, self.undo.acc_declip);
        self.undo.acc_declip = 0.0;
        self.acc_in_l = 0.0;
        self.acc_in_r = 0.0;
        set(&m.in_lufs_m, Loudness::lufs(self.in_loud.m));
        set(&m.in_lufs_s, Loudness::lufs(self.in_loud.s));
        set(&m.balance_db, self.ab.gain_db);
        for k in 0..UNDO_BANDS {
            set(&m.undo_db[k], if self.cfg.undo_core && self.cfg.undo.power { self.undo.gain_db[k] } else { 0.0 });
        }
        self.mpx.publish(&self.cfg, m);
        set(&m.sample_rate, self.fs);
        if self.frames > 0 {
            set(&m.cpu_load, secs / (self.frames as f32 / self.fs));
        }
        self.frames = 0;
        self.fm.publish(&m.fm);
        self.hd.publish(&m.hd);
        self.extra[0].publish(&m.extra[0]);
        self.extra[1].publish(&m.extra[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meters::StationMeters;
    use crate::params::{base_preset, factory_presets, StationConfig};

    fn run(cfg: StationConfig, secs: f32, gain: f32) -> (f32, f32, StationMeters) {
        let m = StationMeters::default();
        let mut st = StationDsp::new(48_000.0, cfg);
        let mut gen = TestProgram::new(48_000.0);
        let mut peak = 0.0f32;
        let mut worst_clip = 0.0f32;
        let blocks = (secs * 100.0) as usize;
        for _ in 0..blocks {
            for _ in 0..480 {
                let (l, r) = gen.next();
                let o = st.process(l * gain, r * gain, &m);
                peak = peak.max(o.fm.0.abs()).max(o.fm.1.abs());
            }
            st.publish(&m, 0.0);
            worst_clip = worst_clip.max(crate::meters::take(&m.fm.clip_db));
        }
        (peak, worst_clip, m)
    }

    #[test]
    fn every_factory_preset_stays_in_range() {
        for p in factory_presets() {
            let mut cfg = StationConfig::default();
            cfg.fm = p.clone();
            let (peak, _, m) = run(cfg, 12.0, 1.0);
            let lufs = crate::meters::get(&m.fm.lufs_s);
            println!("{:12} peak {:.3} out {:.1} LUFS", p.name, peak, lufs);
            assert!(peak <= 1.2, "{} peak {}", p.name, peak);
            assert!(lufs > -30.0 && lufs < -3.0, "{} loudness {}", p.name, lufs);
        }
    }

    #[test]
    fn all_band_counts_work() {
        for nb in 2..=7 {
            let mut cfg = StationConfig::default();
            cfg.fm = base_preset();
            cfg.fm.mb_bands = nb;
            cfg.fm.mb_comp_enable = true;
            let (peak, _, _) = run(cfg, 4.0, 2.0);
            assert!(peak.is_finite() && peak <= 1.2, "{nb} bands peak {peak}");
        }
    }

    #[test]
    fn undo_and_hd_path_run() {
        let mut cfg = StationConfig::default();
        cfg.undo = crate::params::factory_undo_presets()[3].clone();
        cfg.hd_core = true;
        cfg.ab_enable = true;
        cfg.fm.sp_enable = true;
        cfg.fm.dv_enable = true;
        cfg.fm.nr_enable = true;
        cfg.fm.wb2_mode = crate::params::Wb2Mode::BassOnly;
        cfg.fm.wb3.enable = true;
        let (peak, _, _) = run(cfg, 4.0, 1.5);
        assert!(peak.is_finite() && peak <= 1.2);
    }

    #[test]
    fn preemphasis_75us_matches_standard_curve() {
        let p = base_preset();
        let pr = PathProcessor::new(48_000.0, PathKind::Fm, p);
        let g15 = pr.pre.l.response_db(48_000.0, 15_000.0);
        assert!((g15 - 17.0).abs() < 2.0, "{g15}");
    }

    #[test]
    fn rds_checkword_matches_reference() {
        // Known vector: block 0x0000 has checkword 0; parity is linear.
        assert_eq!(rds_crc(0), 0);
        let a = rds_crc(0x1234);
        let b = rds_crc(0x00FF);
        assert_eq!(rds_crc(0x1234 ^ 0x00FF), a ^ b);
        // single bit at LSB: x^10 mod g(x) = g(x) - x^10 = 0x1B9
        assert_eq!(rds_crc(1), 0x1B9);
    }
}

#[cfg(test)]
mod staging_probe {
    use super::*;
    use crate::meters::{get, StationMeters};
    #[test]
    #[ignore]
    fn print_staging() {
        for p in [crate::params::base_preset(), crate::params::factory_presets()[10].clone()] {
            let m = StationMeters::default();
            let mut cfg = crate::params::StationConfig::default();
            cfg.fm = p.clone();
            let mut st = StationDsp::new(48_000.0, cfg);
            let mut gen = TestProgram::new(48_000.0);
            for blk in 0..800 {
                for _ in 0..480 {
                    let (l, r) = gen.next();
                    st.process(l, r, &m);
                }
                st.publish(&m, 0.0);
                if blk % 100 == 99 {
                    let f = &m.fm;
                    println!("{} t={}s in {:.1} LUFS agc {:+.1} wb1 {:+.1} bands {:?} lim {:?} final {:.1} out {:.1} LUFS",
                        p.name, (blk + 1) / 100, get(&m.in_lufs_s), get(&f.input_agc_db), get(&f.wb1_db),
                        (0..5).map(|k| (get(&f.band_agc_db[k]) * 10.0).round() / 10.0).collect::<Vec<_>>(),
                        (0..5).map(|k| (get(&f.band_lim_db[k]) * 10.0).round() / 10.0).collect::<Vec<_>>(),
                        get(&f.final_lim_db), get(&f.lufs_s));
                }
            }
        }
    }
}

#[cfg(test)]
mod decoded_tests {
    use super::*;
    use crate::params::StationConfig;

    #[test]
    fn soft_clipper_matches_program_curve() {
        // continuous at the knee with slope ~1, never above the ceiling
        let fs = 1.0;
        let k = SOFTCLIP_KNEE / SOFTCLIP_FULL_SCALE;
        let below = soft_clip(k * 0.999, fs);
        let above = soft_clip(k * 1.001, fs);
        assert!((above - below).abs() < 0.002, "{below} {above}");
        let ceil = SOFTCLIP_CEILING / SOFTCLIP_FULL_SCALE;
        assert!(soft_clip(100.0, fs) < ceil && soft_clip(100.0, fs) > 0.98 * ceil);
        // full-scale input lands about 1.7 dB down
        let y = soft_clip(1.0, fs);
        assert!((20.0 * y.log10() + 1.67).abs() < 0.05, "{y}");
        assert_eq!(soft_clip(-0.5, fs), -soft_clip(0.5, fs));
    }

    #[test]
    fn auto_balance_evens_a_6db_imbalance_and_recovers_a_lost_channel() {
        let fs = 48_000.0;
        let mut c = StationConfig::default();
        c.ab_enable = true;
        c.ab_integration_s = 3.0;
        let mut ab = AutoBalance::new(fs);
        let mut gen = TestProgram::new(fs);
        let (mut el, mut er) = (0.0f64, 0.0f64);
        for i in 0..(20.0 * fs) as usize {
            let (x, _) = gen.next();
            let (l, r) = ab.process(x * 2.0, x, &c, fs);
            if i > (15.0 * fs) as usize {
                el += (l * l) as f64;
                er += (r * r) as f64;
            }
        }
        let diff = 10.0 * (el / er).log10();
        assert!(diff.abs() < 1.0, "left/right still differ by {diff:.2} dB");

        let mut c2 = StationConfig::default();
        c2.channel_loss_s = 3.0;
        let mut ab2 = AutoBalance::new(fs);
        let mut last = (0.0, 0.0);
        for _ in 0..(6.0 * fs) as usize {
            let (x, _) = gen.next();
            last = ab2.process(0.0, x, &c2, fs);
        }
        assert_eq!(last.0, last.1, "lost left channel should be filled from the right");
    }
}
