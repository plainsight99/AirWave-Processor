//! Lock-free meter values shared between the audio thread and the screen.

use crate::params::{MAX_BANDS, UNDO_BANDS};
use std::sync::atomic::{AtomicU32, Ordering};

/// Meters of one output path (FM or HD).
#[derive(Default)]
pub struct PathMeters {
    pub input_agc_db: AtomicU32,
    pub wb1_db: AtomicU32,
    pub nr_db: AtomicU32,
    /// 0 open, 1 gated, 2 frozen.
    pub gate: AtomicU32,
    /// 0 open, 1 gated, 2 frozen, 3 dry voice.
    pub mb_gate: AtomicU32,
    pub stereo_db: AtomicU32,
    pub bands: AtomicU32,
    pub band_agc_db: [AtomicU32; MAX_BANDS],
    pub band_comp_db: [AtomicU32; MAX_BANDS],
    pub band_lim_db: [AtomicU32; MAX_BANDS],
    pub band_exp_db: [AtomicU32; MAX_BANDS],
    pub ld_lim_db: AtomicU32,
    pub wb2_db: AtomicU32,
    pub wb3_db: AtomicU32,
    pub final_lim_db: AtomicU32,
    pub dry_voice: AtomicU32,
    // held peaks
    pub out_l: AtomicU32,
    pub out_r: AtomicU32,
    pub clip_db: AtomicU32,
    pub bass_clip_db: AtomicU32,
    pub lufs_m: AtomicU32,
    pub lufs_s: AtomicU32,
}

#[derive(Default)]
pub struct StationMeters {
    pub in_l: AtomicU32,
    pub in_r: AtomicU32,
    pub in_lufs_m: AtomicU32,
    pub in_lufs_s: AtomicU32,
    pub balance_db: AtomicU32,
    pub declip_db: AtomicU32,
    pub undo_db: [AtomicU32; UNDO_BANDS],
    pub mpx_peak: AtomicU32,
    pub pilot_pct: AtomicU32,
    pub sample_rate: AtomicU32,
    pub cpu_load: AtomicU32,
    pub auto_pilot_mono: AtomicU32,
    pub mpx_power_dbr: AtomicU32,
    pub power_lim_db: AtomicU32,
    pub fm: PathMeters,
    pub hd: PathMeters,
    pub extra: [PathMeters; 2],
}

/// Raise a held peak. Non-negative f32 bit patterns order like integers.
pub fn put_max(a: &AtomicU32, v: f32) {
    a.fetch_max(v.max(0.0).to_bits(), Ordering::Relaxed);
}
pub fn set(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}
pub fn get(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}
/// Read a held peak and clear it.
pub fn take(a: &AtomicU32) -> f32 {
    f32::from_bits(a.swap(0, Ordering::Relaxed))
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

#[derive(Default, Clone)]
pub struct PathView {
    pub input_agc_db: f32,
    pub wb1_db: f32,
    pub nr_db: f32,
    pub gate: f32,
    pub mb_gate: f32,
    pub stereo_db: f32,
    pub bands: usize,
    pub band_agc_db: [f32; MAX_BANDS],
    pub band_comp_db: [f32; MAX_BANDS],
    pub band_lim_db: [f32; MAX_BANDS],
    pub band_exp_db: [f32; MAX_BANDS],
    pub ld_lim_db: f32,
    pub wb2_db: f32,
    pub wb3_db: f32,
    pub final_lim_db: f32,
    pub dry_voice: f32,
    pub out_l: f32,
    pub out_r: f32,
    pub clip_db: f32,
    pub bass_clip_db: f32,
    pub lufs_m: f32,
    pub lufs_s: f32,
}

impl PathView {
    fn update(&mut self, m: &PathMeters, fall: f32) {
        self.input_agc_db = get(&m.input_agc_db);
        self.wb1_db = get(&m.wb1_db);
        self.nr_db = get(&m.nr_db);
        self.gate = get(&m.gate);
        self.mb_gate = get(&m.mb_gate);
        self.stereo_db = get(&m.stereo_db);
        self.bands = (get(&m.bands) as usize).clamp(2, MAX_BANDS);
        for k in 0..MAX_BANDS {
            self.band_agc_db[k] = get(&m.band_agc_db[k]);
            self.band_comp_db[k] = get(&m.band_comp_db[k]);
            self.band_lim_db[k] = get(&m.band_lim_db[k]);
            self.band_exp_db[k] = get(&m.band_exp_db[k]);
        }
        self.ld_lim_db = get(&m.ld_lim_db);
        self.wb2_db = get(&m.wb2_db);
        self.wb3_db = get(&m.wb3_db);
        self.final_lim_db = get(&m.final_lim_db);
        self.dry_voice = get(&m.dry_voice);
        self.out_l = db(take(&m.out_l)).max(self.out_l - fall).max(-60.0);
        self.out_r = db(take(&m.out_r)).max(self.out_r - fall).max(-60.0);
        self.clip_db = take(&m.clip_db).max(self.clip_db - fall * 0.5).max(0.0);
        self.bass_clip_db = take(&m.bass_clip_db).max(self.bass_clip_db - fall * 0.5).max(0.0);
        self.lufs_m = get(&m.lufs_m).max(-70.0);
        self.lufs_s = get(&m.lufs_s).max(-70.0);
    }
}

/// What the screen shows for one station: peaks with ballistics.
#[derive(Default, Clone)]
pub struct MeterView {
    pub in_l: f32,
    pub in_r: f32,
    pub in_lufs_m: f32,
    pub in_lufs_s: f32,
    pub balance_db: f32,
    pub declip_db: f32,
    pub undo_db: [f32; UNDO_BANDS],
    pub mpx_pct: f32,
    pub pilot_pct: f32,
    pub sample_rate: f32,
    pub cpu_load: f32,
    pub auto_pilot_mono: bool,
    pub mpx_power_dbr: f32,
    pub power_lim_db: f32,
    pub fm: PathView,
    pub hd: PathView,
    pub extra: [PathView; 2],
}

impl MeterView {
    /// Pull new values; peaks fall at about 20 dB per second.
    pub fn update(&mut self, m: &StationMeters, dt: f32) {
        let fall = 20.0 * dt;
        self.in_l = db(take(&m.in_l)).max(self.in_l - fall).max(-60.0);
        self.in_r = db(take(&m.in_r)).max(self.in_r - fall).max(-60.0);
        self.in_lufs_m = get(&m.in_lufs_m).max(-70.0);
        self.in_lufs_s = get(&m.in_lufs_s).max(-70.0);
        self.balance_db = get(&m.balance_db);
        self.declip_db = take(&m.declip_db).max(self.declip_db - fall * 0.3).max(0.0);
        for k in 0..UNDO_BANDS {
            self.undo_db[k] = get(&m.undo_db[k]);
        }
        self.mpx_pct = (take(&m.mpx_peak) * 100.0).max(self.mpx_pct - 60.0 * dt).max(0.0);
        self.pilot_pct = get(&m.pilot_pct);
        self.sample_rate = get(&m.sample_rate);
        self.cpu_load = get(&m.cpu_load);
        self.auto_pilot_mono = get(&m.auto_pilot_mono) > 0.5;
        self.mpx_power_dbr = get(&m.mpx_power_dbr);
        self.power_lim_db = get(&m.power_lim_db);
        self.fm.update(&m.fm, fall);
        self.hd.update(&m.hd, fall);
        self.extra[0].update(&m.extra[0], fall);
        self.extra[1].update(&m.extra[1], fall);
    }
}
