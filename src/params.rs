//! Processing presets (one per output path), Undo presets, station settings, and files.
//! Ranges and defaults are listed in MECHANICS.md.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MAX_BANDS: usize = 7;
pub const NUM_EQ: usize = 6;
pub const UNDO_BANDS: usize = 5;
pub const MAX_STATIONS: usize = 6;
/// Settings layout version; 3 = advanced menus shown by default.
pub const UI_VERSION: u32 = 3;
/// AGC defaults from the program's CNewAgc constructor (0x1416fc8b0): ratio exponent
/// 0x800 / 0x1000 = 0.5, i.e. 2:1; gain limits 0x80000 .. 0x400000 = 1/8 .. 1, i.e. 18 dB.
pub const AGC_RATIO: f32 = 2.0;
pub const AGC_RANGE_DB: f32 = 18.06;
/// Auto Balance range default, float 6.0 stored by the CAutoBalance constructor (0x14172169c).
pub const AUTO_BALANCE_RANGE_DB: f32 = 6.0;
/// Downward expander range: the program's gain floor is 0x400 / 0x1000 = 1/4 (CNoisegate).
pub const NOISEGATE_RANGE_DB: f32 = 12.04;

/// Multiband crossover points for 2..7 bands, from the published band frequencies
/// (geometric middle between neighbouring band edges).
pub fn crossovers(bands: usize) -> Vec<f32> {
    match bands.clamp(2, MAX_BANDS) {
        2 => vec![180.0],
        3 => vec![141.0, 1628.0],
        4 => vec![42.0, 250.0, 4382.0],
        5 => vec![42.0, 211.0, 993.0, 4886.0],
        6 => vec![42.0, 157.0, 551.0, 1929.0, 7152.0],
        _ => vec![42.0, 131.0, 378.0, 1098.0, 3183.0, 9777.0],
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum PreEmphasis {
    Off,
    Us50,
    Us75,
}

impl PreEmphasis {
    pub fn tau(self) -> Option<f32> {
        match self {
            PreEmphasis::Off => None,
            PreEmphasis::Us50 => Some(50e-6),
            PreEmphasis::Us75 => Some(75e-6),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            PreEmphasis::Off => "Off (flat)",
            PreEmphasis::Us50 => "50 µs",
            PreEmphasis::Us75 => "75 µs",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum EqType {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    BandPass,
    Notch,
}

impl EqType {
    pub const ALL: [EqType; 7] = [EqType::Peak, EqType::LowShelf, EqType::HighShelf, EqType::LowPass, EqType::HighPass, EqType::BandPass, EqType::Notch];
    pub fn label(self) -> &'static str {
        match self {
            EqType::Peak => "Parametric",
            EqType::LowShelf => "Low Shelf",
            EqType::HighShelf => "High Shelf",
            EqType::LowPass => "Low Pass",
            EqType::HighPass => "High Pass",
            EqType::BandPass => "Band Pass",
            EqType::Notch => "Notch",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wb2Mode {
    Off,
    PreMultiband,
    PostMultiband,
    BassOnly,
}

impl Wb2Mode {
    pub const ALL: [Wb2Mode; 4] = [Wb2Mode::Off, Wb2Mode::PreMultiband, Wb2Mode::PostMultiband, Wb2Mode::BassOnly];
    pub fn label(self) -> &'static str {
        match self {
            Wb2Mode::Off => "Off",
            Wb2Mode::PreMultiband => "Before multiband",
            Wb2Mode::PostMultiband => "After multiband",
            Wb2Mode::BassOnly => "Bass Only (bass compressor)",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Basic,
    Intermediate,
    Expert,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Basic => "Basic",
            Level::Intermediate => "Intermediate",
            Level::Expert => "Expert",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct EqBand {
    pub enabled: bool,
    pub kind: EqType,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct BandParams {
    /// Multiband AGC target, relative to the band's nominal level.
    pub agc_target_db: f32,
    pub agc_attack_ms: f32,
    pub agc_release_ms: f32,
    /// Expert: ratio used above the target (0 = same as Power).
    pub agc_ratio_override: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    /// Expert: detector delay so transients pass before compression.
    pub comp_sc_delay_ms: f32,
    /// Multiband limiter threshold, relative.
    pub lim_threshold_db: f32,
    /// Band Mix output level.
    pub mix_db: f32,
    /// Expert: dry-voice limiter threshold offset.
    pub dv_lim_offset_db: f32,
    /// MB AGC drive into this band.
    pub drive_db: f32,
    /// Compressor maximum gain reduction for this band.
    pub comp_range_db: f32,
    /// Compressor progressive release 0..10.
    pub comp_progressive: f32,
    /// Downward expander threshold, relative to the expander target.
    pub exp_threshold_db: f32,
    pub exp_attack_ms: f32,
    pub exp_release_ms: f32,
    /// Dry voice: AGC target offset and speeds used while bare voice is detected.
    pub dv_agc_target_db: f32,
    pub dv_attack_ms: f32,
    pub dv_release_ms: f32,
}

impl Default for BandParams {
    fn default() -> Self {
        BandParams {
            agc_target_db: 0.0,
            agc_attack_ms: 1500.0,
            agc_release_ms: 3000.0,
            agc_ratio_override: 0.0,
            comp_ratio: 3.0,
            comp_attack_ms: 30.0,
            comp_release_ms: 250.0,
            comp_sc_delay_ms: 0.0,
            lim_threshold_db: 0.0,
            mix_db: 0.0,
            dv_lim_offset_db: 3.0,
            drive_db: 0.0,
            comp_range_db: 12.0,
            comp_progressive: 0.0,
            exp_threshold_db: 0.0,
            exp_attack_ms: 20.0,
            exp_release_ms: 300.0,
            dv_agc_target_db: -1.0,
            dv_attack_ms: 400.0,
            dv_release_ms: 900.0,
        }
    }
}

/// Settings of one AGC or compressor stage.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct AgcParams {
    pub enable: bool,
    /// Target level (AGC) or threshold (compressor), dBFS.
    pub target_db: f32,
    pub range_db: f32,
    /// Ratio 1..20 ("Power").
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Stage bypass (audio passes, the detector keeps measuring).
    pub bypass: bool,
    /// Max G/R: the most the stage may turn down (range_db is the most it may turn up).
    pub max_gr_db: f32,
    /// Progressive release 0..10: release speeds up the further the gain is from where it wants to be.
    pub progressive: f32,
    pub gate_db: f32,
    pub freeze_db: f32,
    /// Sidechain delay: the detector hears the audio this much later.
    pub sc_delay_ms: f32,
    /// Sidechain parametric EQ (detector only), three bands.
    pub sc_peq: [ScBand; 3],
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct ScBand {
    pub kind: EqType,
    pub freq: f32,
    pub q: f32,
    pub level_db: f32,
}

pub fn sc_peq_default() -> [ScBand; 3] {
    [
        ScBand { kind: EqType::LowShelf, freq: 150.0, q: 0.7, level_db: 0.0 },
        ScBand { kind: EqType::Peak, freq: 1000.0, q: 0.8, level_db: 0.0 },
        ScBand { kind: EqType::HighShelf, freq: 5000.0, q: 0.7, level_db: 0.0 },
    ]
}

impl Default for AgcParams {
    fn default() -> Self {
        AgcParams {
            enable: true,
            target_db: -18.0,
            range_db: 12.0,
            ratio: 3.0,
            attack_ms: 2000.0,
            release_ms: 4000.0,
            bypass: false,
            max_gr_db: 18.0,
            progressive: 0.0,
            gate_db: -45.0,
            freeze_db: -55.0,
            sc_delay_ms: 0.0,
            sc_peq: sc_peq_default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum BassSlope {
    One,
    Two,
    OnePlusTwo,
}

impl BassSlope {
    pub fn label(self) -> &'static str {
        match self {
            BassSlope::One => "1 (gentle)",
            BassSlope::Two => "2 (steep)",
            BassSlope::OnePlusTwo => "1+2 (mixed)",
        }
    }
}

/// One band of the multiband stereo enhancer.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct StBand {
    /// Target L-R / L+R width, percent.
    pub target_width: f32,
    pub max_gain_db: f32,
    pub max_gr_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
}

pub const ST_BANDS: usize = 3;
pub const ST_SPLITS: [f32; ST_BANDS - 1] = [300.0, 3000.0];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ProcParams {
    pub name: String,
    pub description: String,
    pub author: String,
    /// Preset Protection: a protected preset can be used but not changed or saved over.
    pub protected: bool,
    pub bypass: bool,
    pub bypass_gain_db: f32,

    // Phase processing
    pub phase_rotator: bool,
    pub phase_scrambler: bool,
    pub bass_efx: bool,
    pub bass_efx_level: f32,
    /// Phase rotation level: how many rotation sections (1..4).
    pub phase_rot_level: f32,

    // Downward expanders (noise reduction)
    pub nr_enable: bool,
    pub nr_amount_db: f32,
    pub nr_threshold_db: f32,
    pub nr_attack_ms: f32,
    pub nr_release_ms: f32,

    // Input AGC and Wideband AGC 1
    pub input_agc: AgcParams,
    pub wb1: AgcParams,

    // Solar Plexus (sub-harmonic bass enhancement)
    pub sp_enable: bool,
    pub sp_punch: f32,
    pub sp_depth: f32,
    pub sp_muscle: f32,
    /// Input cut-off of the bass detector, Hz.
    pub sp_cutoff_hz: f32,
    /// Auto Sense: back off when the material already has enough bass.
    pub sp_autosense: bool,
    /// High-pass on the added bass, Hz.
    pub sp_hpf_hz: f32,

    // Parametric EQ and the Basic spectral-balance sliders
    pub eq_enable: bool,
    pub eq: [EqBand; NUM_EQ],
    pub deep_bass: f32,
    pub warmth: f32,
    pub presence: f32,
    pub brilliance: f32,

    // Stereo enhancer
    pub st_enable: bool,
    pub st_amount: f32,
    pub st_speed: f32,
    pub st_bands: [StBand; ST_BANDS],
    /// Coupled controls: shift every band at once.
    pub st_width_cpl: f32,
    pub st_maxgain_cpl: f32,
    pub st_maxgr_cpl: f32,
    pub st_speed_cpl: f32,

    // Multiband
    pub mb_bands: usize,
    pub mb_gate_db: f32,
    pub mb_freeze_db: f32,
    pub mb_agc_range_db: f32,
    pub mb_agc_ratio: f32,
    pub mb_comp_enable: bool,
    pub mb_comp_drive_db: f32,
    pub mb_comp_threshold_db: f32,
    pub bands: [BandParams; MAX_BANDS],
    // coupled multiband controls (shift every band)
    pub mb_target_cpl: f32,
    pub mb_mix_cpl: f32,
    pub mb_drive_cpl: f32,
    pub mb_speed_cpl: f32,
    pub mb_peaksense: f32,
    pub mb_progressive: f32,
    pub mb_gate_delay_ms: f32,
    pub mb_comp_range_cpl: f32,
    pub mb_comp_ratio_cpl: f32,
    pub mb_comp_speed_cpl: f32,
    pub mb_comp_prog_cpl: f32,
    pub mb_comp_scdelay_cpl: f32,
    pub mb_lim_cpl: f32,
    pub mb_limiters: bool,
    pub exp_target_cpl: f32,
    pub exp_speed_cpl: f32,
    pub dv_speed_cpl: f32,
    pub dv_target_cpl: f32,
    pub dv_lim_cpl: f32,

    // Dry voice detector
    pub dv_enable: bool,
    pub dv_sensitivity: f32,

    // Wideband AGC 2 and 3
    pub wb2_mode: Wb2Mode,
    pub wb2: AgcParams,
    pub wb3: AgcParams,

    // Final
    pub bass_clip_enable: bool,
    pub bass_clip_db: f32,
    pub bass_clip_slope: BassSlope,
    /// Loudness limiter (BS.1770): turns down slowly when loudness passes the threshold.
    pub ld_lim_enable: bool,
    pub ld_lim_threshold_lufs: f32,
    pub ld_lim_integration_s: f32,
    /// Diversity delay, ms (to line the FM path up with HD).
    pub diversity_delay_ms: f32,
    pub final_clip_drive_db: f32,
    pub final_lim_drive_db: f32,
    pub pre_emphasis: PreEmphasis,
    pub lowpass_hz: f32,
    /// HD/streaming path only: high-frequency reduction.
    pub hd_treble_db: f32,
}

impl Default for ProcParams {
    fn default() -> Self {
        base_preset()
    }
}

fn eq_default() -> [EqBand; NUM_EQ] {
    let f = [60.0, 150.0, 400.0, 1200.0, 3500.0, 9000.0];
    let mut out = [EqBand { enabled: true, kind: EqType::Peak, freq: 100.0, gain_db: 0.0, q: 1.0 }; NUM_EQ];
    for (b, fr) in out.iter_mut().zip(f) {
        b.freq = fr;
    }
    out
}

/// The neutral starting point every factory preset is derived from.
pub fn base_preset() -> ProcParams {
    let mut bands = [BandParams::default(); MAX_BANDS];
    // slower AGC timing for the lowest bands, faster up high
    let atk = [3000.0, 2500.0, 2000.0, 1500.0, 1200.0, 1000.0, 800.0];
    let rel = [5000.0, 4000.0, 3500.0, 3000.0, 2500.0, 2000.0, 1800.0];
    let catk = [60.0, 40.0, 25.0, 15.0, 10.0, 6.0, 4.0];
    let crel = [500.0, 400.0, 300.0, 250.0, 200.0, 150.0, 120.0];
    for k in 0..MAX_BANDS {
        bands[k].agc_attack_ms = atk[k];
        bands[k].agc_release_ms = rel[k];
        bands[k].comp_attack_ms = catk[k];
        bands[k].comp_release_ms = crel[k];
    }
    ProcParams {
        name: "Neutral".into(),
        author: "AirWave".into(),
        protected: false,
        bypass_gain_db: 0.0,
        phase_rot_level: 4.0,
        description: "Open and even: keeps transients and dynamics, no part of the spectrum pushed. A good starting point.".into(),
        bypass: false,
        phase_rotator: false,
        phase_scrambler: true,
        bass_efx: false,
        bass_efx_level: 5.0,
        nr_enable: false,
        // CNoisegate (ctor 0x1416fb0a0): gain floor 0x400/0x1000 = 1/4 -> 12 dB range
        nr_amount_db: NOISEGATE_RANGE_DB,
        nr_threshold_db: -55.0,
        nr_attack_ms: 20.0,
        nr_release_ms: 300.0,
        input_agc: AgcParams { enable: true, target_db: -18.0, range_db: AGC_RANGE_DB, ratio: AGC_RATIO, attack_ms: 4000.0, release_ms: 8000.0, gate_db: -45.0, freeze_db: -55.0, ..AgcParams::default() },
        wb1: AgcParams { enable: true, target_db: -16.0, range_db: 6.0, ratio: 2.0, attack_ms: 300.0, release_ms: 1500.0, ..AgcParams::default() },
        sp_enable: false,
        sp_punch: 0.0,
        sp_depth: 0.0,
        sp_muscle: 0.0,
        sp_cutoff_hz: 100.0,
        sp_autosense: true,
        sp_hpf_hz: 25.0,
        eq_enable: true,
        eq: eq_default(),
        deep_bass: 0.0,
        warmth: 0.0,
        presence: 0.0,
        brilliance: 0.0,
        st_enable: true,
        st_amount: 50.0,
        st_speed: 5.0,
        st_bands: [
            StBand { target_width: 60.0, max_gain_db: 2.0, max_gr_db: 3.0, attack_ms: 1500.0, release_ms: 1500.0 },
            StBand { target_width: 100.0, max_gain_db: 6.0, max_gr_db: 6.0, attack_ms: 800.0, release_ms: 800.0 },
            StBand { target_width: 100.0, max_gain_db: 6.0, max_gr_db: 6.0, attack_ms: 600.0, release_ms: 600.0 },
        ],
        st_width_cpl: 0.0,
        st_maxgain_cpl: 0.0,
        st_maxgr_cpl: 0.0,
        st_speed_cpl: 0.0,
        mb_bands: 5,
        mb_gate_db: -40.0,
        mb_freeze_db: -50.0,
        mb_agc_range_db: 8.0,
        mb_agc_ratio: AGC_RATIO,
        mb_comp_enable: false,
        mb_comp_drive_db: 3.0,
        mb_comp_threshold_db: 0.0,
        bands,
        mb_target_cpl: 0.0,
        mb_mix_cpl: 0.0,
        mb_drive_cpl: 0.0,
        mb_speed_cpl: 0.0,
        mb_peaksense: 3.0,
        mb_progressive: 0.0,
        mb_gate_delay_ms: 100.0,
        mb_comp_range_cpl: 0.0,
        mb_comp_ratio_cpl: 0.0,
        mb_comp_speed_cpl: 0.0,
        mb_comp_prog_cpl: 0.0,
        mb_comp_scdelay_cpl: 0.0,
        mb_lim_cpl: 0.0,
        mb_limiters: true,
        exp_target_cpl: 0.0,
        exp_speed_cpl: 0.0,
        dv_speed_cpl: 0.0,
        dv_target_cpl: 0.0,
        dv_lim_cpl: 0.0,
        dv_enable: false,
        dv_sensitivity: 5.0,
        wb2_mode: Wb2Mode::Off,
        wb2: AgcParams { enable: true, target_db: -14.0, range_db: 12.0, ratio: 3.0, attack_ms: 20.0, release_ms: 300.0, ..AgcParams::default() },
        wb3: AgcParams { enable: false, target_db: -10.0, range_db: 12.0, ratio: 2.0, attack_ms: 10.0, release_ms: 200.0, ..AgcParams::default() },
        bass_clip_enable: true,
        bass_clip_db: -4.0,
        bass_clip_slope: BassSlope::Two,
        ld_lim_enable: false,
        ld_lim_threshold_lufs: -16.0,
        ld_lim_integration_s: 10.0,
        diversity_delay_ms: 0.0,
        final_clip_drive_db: 0.0,
        final_lim_drive_db: 0.0,
        pre_emphasis: PreEmphasis::Us75,
        lowpass_hz: 15_000.0,
        hd_treble_db: 0.0,
    }
}

fn preset(name: &str, desc: &str, f: impl FnOnce(&mut ProcParams)) -> ProcParams {
    let mut p = base_preset();
    p.name = name.into();
    p.description = desc.into();
    f(&mut p);
    p
}

/// Our own factory presets: general music presets from least to most processed, then
/// three format presets.
pub fn factory_presets() -> Vec<ProcParams> {
    vec![
        base_preset(),
        preset("Crisp", "Like Neutral, with more clarity in the presence range.", |p| {
            p.presence = 2.0;
        }),
        preset("Sparkle", "Extra top-end shine with a little more bass to balance it.", |p| {
            p.presence = 1.5;
            p.brilliance = 3.0;
            p.deep_bass = 1.5;
        }),
        preset("Velvet", "Fuller bass and a more even spectrum than Neutral.", |p| {
            p.deep_bass = 2.0;
            p.mb_agc_ratio = 3.5;
            p.mb_agc_range_db = 10.0;
        }),
        preset("Rich", "Denser and warmer, with prominent bass and smooth highs.", |p| {
            p.deep_bass = 3.0;
            p.warmth = 2.0;
            p.brilliance = -1.0;
            p.mb_comp_enable = true;
            p.mb_comp_drive_db = 2.0;
        }),
        preset("Upfront", "Rich texture with more bass and brightness, less warmth.", |p| {
            p.deep_bass = 3.5;
            p.warmth = -1.0;
            p.presence = 2.0;
            p.brilliance = 2.0;
            p.mb_comp_enable = true;
            p.mb_comp_drive_db = 3.0;
        }),
        preset("Impact", "Hard-hitting bass texture and a bright top.", |p| {
            p.deep_bass = 4.0;
            p.brilliance = 3.0;
            p.sp_enable = true;
            p.sp_punch = 4.0;
            p.bass_efx = true;
            p.bass_efx_level = 6.0;
            p.final_clip_drive_db = 1.0;
        }),
        preset("Polished", "Warm like Rich, with crisper highs; finished but not overdone.", |p| {
            p.warmth = 2.0;
            p.brilliance = 2.0;
            p.mb_comp_enable = true;
            p.mb_comp_drive_db = 2.5;
            p.mb_bands = 6;
        }),
        preset("Compact", "Bright, compressed radio sound with a very steady spectrum.", |p| {
            p.presence = 2.0;
            p.mb_agc_ratio = 6.0;
            p.mb_agc_range_db = 12.0;
            p.mb_comp_enable = true;
            p.mb_comp_drive_db = 5.0;
            p.mb_bands = 7;
            p.final_clip_drive_db = 1.5;
        }),
        preset("Fire", "Processed and loud, strong bass, lean mid-bass, forward presence.", |p| {
            p.deep_bass = 3.0;
            p.warmth = -2.0;
            p.presence = 3.0;
            p.mb_agc_ratio = 6.0;
            p.mb_comp_enable = true;
            p.mb_comp_drive_db = 5.0;
            p.mb_bands = 7;
            p.final_clip_drive_db = 2.0;
        }),
        preset("Maximum", "The most processed: dense, big bass, prominent highs.", |p| {
            p.deep_bass = 4.0;
            p.brilliance = 3.0;
            p.mb_agc_ratio = 8.0;
            p.mb_agc_range_db = 12.0;
            p.mb_comp_enable = true;
            p.mb_comp_drive_db = 7.0;
            p.mb_bands = 7;
            p.wb2_mode = Wb2Mode::BassOnly;
            p.final_clip_drive_db = 3.0;
            p.final_lim_drive_db = 2.0;
        }),
        preset("Concert", "For classical: transparent control of very wide dynamics, gentle EQ.", |p| {
            p.input_agc.ratio = 1.6;
            p.input_agc.attack_ms = 8000.0;
            p.input_agc.release_ms = 15000.0;
            p.wb1.enable = false;
            p.mb_agc_ratio = 1.5;
            p.mb_agc_range_db = 4.0;
            p.st_amount = 40.0;
            p.phase_scrambler = false;
            p.final_clip_drive_db = -2.0;
        }),
        preset("Spoken", "For talk: phase rotator on, fast multiband timing for varying mic levels.", |p| {
            p.phase_rotator = true;
            p.dv_enable = true;
            p.nr_enable = true;
            for b in p.bands.iter_mut() {
                b.agc_attack_ms *= 0.4;
                b.agc_release_ms *= 0.4;
            }
            p.st_enable = false;
            p.deep_bass = -2.0;
            p.presence = 1.0;
        }),
        preset("Stadium", "For sports: voice-first with slower timing and stronger gating so crowd noise doesn't swell in pauses.", |p| {
            p.phase_rotator = true;
            p.dv_enable = true;
            p.nr_enable = true;
            p.nr_threshold_db = -48.0;
            p.input_agc.gate_db = -38.0;
            p.mb_gate_db = -34.0;
            for b in p.bands.iter_mut() {
                b.agc_attack_ms *= 1.5;
                b.agc_release_ms *= 1.5;
            }
        }),
    ]
}

// ---------- Undo (declipper + multiband expander) ----------

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct UndoParams {
    pub name: String,
    pub power: bool,
    pub bypass: bool,
    pub declip_enable: bool,
    pub declip_level: f32,
    pub exp_enable: bool,
    /// Density detector band weighting: row = expander band, column = detector band.
    pub weights: [[f32; UNDO_BANDS]; UNDO_BANDS],
    pub ratio_attack: f32,
    pub ratio_release: f32,
    pub exp_start_db: [f32; UNDO_BANDS],
    pub transition_db: [f32; UNDO_BANDS],
    pub peak_attack_ms: [f32; UNDO_BANDS],
    pub peak_release_ms: [f32; UNDO_BANDS],
    pub rel_threshold_db: [f32; UNDO_BANDS],
    pub wb_distance_db: [f32; UNDO_BANDS],
    pub max_gain_db: [f32; UNDO_BANDS],
    pub exp_attack_ms: [f32; UNDO_BANDS],
    pub exp_release_ms: [f32; UNDO_BANDS],
    pub min_ratio: [f32; UNDO_BANDS],
    pub max_ratio: [f32; UNDO_BANDS],
}

impl Default for UndoParams {
    fn default() -> Self {
        let mut w = [[0.0; UNDO_BANDS]; UNDO_BANDS];
        for (i, row) in w.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = match (i as i32 - j as i32).abs() {
                    0 => 80.0,
                    1 => 10.0,
                    _ => 0.0,
                };
            }
        }
        UndoParams {
            name: "Undo Normal".into(),
            power: false,
            bypass: false,
            declip_enable: true,
            declip_level: 5.0,
            exp_enable: true,
            weights: w,
            ratio_attack: 100.0,
            ratio_release: 100.0,
            exp_start_db: [10.0; UNDO_BANDS],
            transition_db: [4.0; UNDO_BANDS],
            peak_attack_ms: [5.0; UNDO_BANDS],
            peak_release_ms: [800.0; UNDO_BANDS],
            rel_threshold_db: [-10.0; UNDO_BANDS],
            wb_distance_db: [-10.0; UNDO_BANDS],
            max_gain_db: [3.0; UNDO_BANDS],
            exp_attack_ms: [10.0; UNDO_BANDS],
            exp_release_ms: [150.0; UNDO_BANDS],
            min_ratio: [1.0; UNDO_BANDS],
            max_ratio: [2.0; UNDO_BANDS],
        }
    }
}

pub fn factory_undo_presets() -> Vec<UndoParams> {
    let normal = UndoParams { power: true, ..UndoParams::default() };
    let mut off = UndoParams::default();
    off.name = "Undo Off".into();
    let mut light = normal.clone();
    light.name = "Undo Light".into();
    light.declip_level = 3.0;
    light.max_ratio = [1.5; UNDO_BANDS];
    light.rel_threshold_db = [-8.0; UNDO_BANDS];
    let mut strong = normal.clone();
    strong.name = "Undo Strong".into();
    strong.declip_level = 7.0;
    strong.max_ratio = [3.0; UNDO_BANDS];
    strong.rel_threshold_db = [-14.0; UNDO_BANDS];
    strong.max_gain_db = [5.0; UNDO_BANDS];
    vec![off, light, normal, strong]
}

// ---------- RDS ----------

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct RdsConfig {
    pub enable: bool,
    /// Programme Identification, 4 hex digits.
    pub pi: String,
    /// Programme Service name, up to 8 characters.
    pub ps: String,
    /// RadioText, up to 64 characters.
    pub rt: String,
    pub pty: u8,
    pub tp: bool,
    pub ta: bool,
    pub music: bool,
    pub injection_pct: f32,
}

impl Default for RdsConfig {
    fn default() -> Self {
        RdsConfig { enable: true, pi: "C201".into(), ps: "AIRWAVE".into(), rt: "Now playing on AirWave".into(), pty: 10, tp: false, ta: false, music: true, injection_pct: 4.0 } // rds_level default 4.0 % (sub_14136bdf0)
    }
}

// ---------- stations ----------

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum FmOutputMode {
    Monitor,
    PreEmphasized,
    Mpx,
}

impl FmOutputMode {
    pub fn label(self) -> &'static str {
        match self {
            FmOutputMode::Monitor => "Audio, de-emphasized (for listening)",
            FmOutputMode::PreEmphasized => "Audio, pre-emphasized (flat transmitter input)",
            FmOutputMode::Mpx => "FM stereo MPX / composite (192 kHz)",
        }
    }
}

/// An extra HD/streaming output path (B or Streaming).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ExtraPath {
    pub enabled: bool,
    pub output_device: Option<String>,
    pub level_db: f32,
    pub params: ProcParams,
    pub loaded: ProcParams,
    pub backup: Option<ProcParams>,
}

impl Default for ExtraPath {
    fn default() -> Self {
        let mut p = base_preset();
        p.pre_emphasis = PreEmphasis::Off;
        p.lowpass_hz = 20_000.0;
        ExtraPath { enabled: false, output_device: None, level_db: -1.0, loaded: p.clone(), params: p, backup: None }
    }
}

/// Where Client Audio (monitoring) listens.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Patch {
    Input,
    PostUndo,
    Fm,
    HdA,
    HdB,
    Streaming,
}

impl Patch {
    pub const ALL: [Patch; 6] = [Patch::Input, Patch::PostUndo, Patch::Fm, Patch::HdA, Patch::HdB, Patch::Streaming];
    pub fn label(self) -> &'static str {
        match self {
            Patch::Input => "Input (unprocessed)",
            Patch::PostUndo => "After Undo",
            Patch::Fm => "FM output (de-emphasized)",
            Patch::HdA => "HD output A",
            Patch::HdB => "HD output B",
            Patch::Streaming => "Streaming output",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct StationConfig {
    pub name: String,
    pub location: String,
    pub enabled: bool,
    pub audio_running: bool,
    pub source: String,
    pub input_device: Option<String>,
    pub fm_output_device: Option<String>,
    pub hd_output_device: Option<String>,
    pub sample_rate: u32,
    pub input_gain_db: f32,
    pub input_balance_db: f32,
    // Auto Balance
    pub ab_enable: bool,
    pub ab_range_db: f32,
    pub ab_integration_s: f32,
    pub channel_loss_s: f32,
    // cores
    pub fm_core: bool,
    pub hd_core: bool,
    pub undo_core: bool,
    pub stereo_gen: bool,
    // outputs
    pub fm_output_mode: FmOutputMode,
    pub fm_output_level_db: f32,
    pub hd_output_level_db: f32,
    pub pilot_pct: f32,
    pub stereo: bool,
    pub rds: RdsConfig,
    // stereo generator / MPX controls
    pub demod_clip_pct: f32,
    pub mpx_out_delay_ms: f32,
    pub rf_bw_ctrl: bool,
    pub mono_bass: bool,
    pub mono_bass_hz: f32,
    pub auto_pilot: bool,
    pub auto_pilot_sense_db: f32,
    pub auto_pilot_mono_headroom: bool,
    pub power_limit: bool,
    pub power_limit_dbr: f32,
    pub mpx_clipper: bool,
    pub mpx_clip_lows_db: f32,
    pub mpx_clip_highs_db: f32,
    // MPX over network (open PCM codec, see mpx_transport.rs)
    pub mpx_net: bool,
    /// Destination as host:port (unicast or multicast).
    pub mpx_net_addr: String,
    pub mpx_net_16bit: bool,
    // AES67 (RTP, see aes67.rs): input stream and FM / HD A outputs, as address:port or a
    // Livewire channel number
    pub aes67_in_addr: String,
    /// The input stream's format (set by loading the sender's SDP)
    pub aes67_in_rate: u32,
    pub aes67_in_channels: u16,
    pub aes67_in_16bit: bool,
    /// Network interface for the streams, by name (en0, eth0...); empty = the system's choice
    pub net_interface: String,
    pub aes67_fm_out: bool,
    pub aes67_fm_addr: String,
    pub aes67_hd_out: bool,
    pub aes67_hd_addr: String,
    // extra output paths: B and Streaming
    pub extra: [ExtraPath; 2],
    // Client Audio (monitoring)
    pub monitor_on: bool,
    pub monitor_device: Option<String>,
    pub monitor_patch: Patch,
    pub monitor_volume_db: f32,
    pub monitor_buffer_ms: f32,
    // processing
    pub level: Level,
    pub fm: ProcParams,
    pub fm_loaded: ProcParams,
    pub fm_backup: Option<ProcParams>,
    pub hd: ProcParams,
    pub hd_loaded: ProcParams,
    pub hd_backup: Option<ProcParams>,
    pub undo: UndoParams,
    pub undo_loaded: UndoParams,
}

impl Default for StationConfig {
    fn default() -> Self {
        let fm = base_preset();
        let mut hd = base_preset();
        hd.pre_emphasis = PreEmphasis::Off;
        hd.lowpass_hz = 20_000.0;
        StationConfig {
            name: "Station 1".into(),
            location: "Studio A".into(),
            enabled: true,
            audio_running: false,
            source: "test".into(),
            input_device: None,
            fm_output_device: None,
            hd_output_device: None,
            sample_rate: 48_000,
            input_gain_db: 0.0,
            input_balance_db: 0.0,
            ab_enable: false,
            ab_range_db: AUTO_BALANCE_RANGE_DB,
            ab_integration_s: 10.0,
            channel_loss_s: 0.0,
            fm_core: true,
            hd_core: false,
            undo_core: true,
            stereo_gen: true,
            fm_output_mode: FmOutputMode::Monitor,
            fm_output_level_db: -1.0,
            hd_output_level_db: -1.0,
            pilot_pct: 9.0,
            stereo: true,
            rds: RdsConfig::default(),
            // control table sub_1413631e0: clip_demodulated_peaks default 150, range 100..150
            demod_clip_pct: 150.0,
            mpx_out_delay_ms: 0.0,
            // spectral_limiter_enable defaults off (sub_1413631e0)
            rf_bw_ctrl: false,
            // mono_bass_freq (sub_1413631e0): Off or 60..140 Hz in 20 Hz steps, default 100 Hz
            mono_bass: true,
            mono_bass_hz: 100.0,
            auto_pilot: false,
            auto_pilot_sense_db: 0.0,
            auto_pilot_mono_headroom: true,
            power_limit: false,
            power_limit_dbr: 0.0,
            mpx_clipper: false,
            mpx_clip_lows_db: 0.0,
            mpx_clip_highs_db: 0.0,
            mpx_net: false,
            mpx_net_addr: "127.0.0.1:5810".into(),
            mpx_net_16bit: false,
            aes67_in_addr: "239.69.1.1:5004".into(),
            aes67_in_rate: 48_000,
            aes67_in_channels: 2,
            aes67_in_16bit: false,
            net_interface: String::new(),
            aes67_fm_out: false,
            aes67_fm_addr: "239.69.1.2:5004".into(),
            aes67_hd_out: false,
            aes67_hd_addr: "239.69.1.3:5004".into(),
            extra: [ExtraPath::default(), ExtraPath::default()],
            monitor_on: false,
            monitor_device: None,
            monitor_patch: Patch::Fm,
            monitor_volume_db: -12.0,
            monitor_buffer_ms: 40.0,
            level: Level::Intermediate,
            fm_loaded: fm.clone(),
            fm,
            fm_backup: None,
            hd_loaded: hd.clone(),
            hd,
            hd_backup: None,
            undo: UndoParams::default(),
            undo_loaded: UndoParams::default(),
        }
    }
}

pub fn default_stations() -> Vec<StationConfig> {
    (0..MAX_STATIONS)
        .map(|i| StationConfig { name: format!("Station {}", i + 1), enabled: i == 0, ..StationConfig::default() })
        .collect()
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct AppSettings {
    pub num_stations: usize,
    pub selected: usize,
    pub stations: Vec<StationConfig>,
    pub meter_hold_s: f32,
    pub graph_seconds: f32,
    pub show_graphs: bool,
    pub ui_version: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings { num_stations: 6, selected: 0, stations: default_stations(), meter_hold_s: 1.5, graph_seconds: 30.0, show_graphs: true, ui_version: UI_VERSION }
    }
}

// ---------- files ----------

/// macOS Application Support, Linux XDG config.
pub fn config_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"))
    };
    base.join("airwave-processor")
}

pub fn presets_dir() -> PathBuf {
    config_dir().join("presets")
}
pub fn undo_presets_dir() -> PathBuf {
    config_dir().join("undo-presets")
}

fn safe_file_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    let s = s.trim().to_string();
    if s.is_empty() { "preset".into() } else { s }
}

fn load_dir<T: for<'de> Deserialize<'de>>(dir: &Path, name_of: impl Fn(&T) -> String) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json") {
                if let Some(v) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<T>(&t).ok()) {
                    out.push(v);
                }
            }
        }
    }
    out.sort_by_key(|v| name_of(v).to_lowercase());
    out
}

pub fn load_user_presets() -> Vec<ProcParams> {
    load_dir(&presets_dir(), |p: &ProcParams| p.name.clone())
}
pub fn load_user_undo_presets() -> Vec<UndoParams> {
    load_dir(&undo_presets_dir(), |p: &UndoParams| p.name.clone())
}

pub fn user_preset_path(name: &str) -> PathBuf {
    presets_dir().join(format!("{}.json", safe_file_name(name)))
}

pub fn save_json<T: Serialize>(path: &Path, v: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let txt = serde_json::to_string_pretty(v).map_err(std::io::Error::other)?;
    std::fs::write(path, txt)
}

pub fn save_user_preset(p: &ProcParams) -> std::io::Result<PathBuf> {
    let path = user_preset_path(&p.name);
    save_json(&path, p)?;
    Ok(path)
}

pub fn save_user_undo_preset(p: &UndoParams) -> std::io::Result<PathBuf> {
    let path = undo_presets_dir().join(format!("{}.json", safe_file_name(&p.name)));
    save_json(&path, p)?;
    Ok(path)
}

pub fn delete_user_preset(name: &str) -> std::io::Result<()> {
    std::fs::remove_file(user_preset_path(name))
}

pub fn load_preset_file(path: &Path) -> Result<ProcParams, String> {
    let txt = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&txt).map_err(|e| format!("Not a preset file: {e}"))
}

pub fn load_settings() -> AppSettings {
    let mut s: AppSettings = std::fs::read_to_string(config_dir().join("settings-v2.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    while s.stations.len() < MAX_STATIONS {
        let i = s.stations.len();
        s.stations.push(StationConfig { name: format!("Station {}", i + 1), enabled: false, ..StationConfig::default() });
    }
    s.num_stations = s.num_stations.clamp(1, MAX_STATIONS);
    if s.ui_version < UI_VERSION {
        for st in s.stations.iter_mut() {
            if st.level == Level::Basic {
                st.level = Level::Intermediate;
            }
        }
        s.ui_version = UI_VERSION;
    }
    s.selected = s.selected.min(s.num_stations - 1);
    s
}

pub fn save_settings(s: &AppSettings) {
    let _ = save_json(&config_dir().join("settings-v2.json"), s);
}
