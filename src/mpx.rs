//! The FM composite (MPX): stereo generator, MPX processing and RDS, as one class.
//!
//! [`MpxGenerator`] takes the FM path's processed, pre-emphasized left/right audio and builds
//! the composite signal a transmitter's exciter wants: L+R, a 19 kHz pilot, L-R on 38 kHz
//! (twice the pilot phase) and RDS on 57 kHz (three times), with the processing in between:
//! de-modulated clip, mono bass, Auto Pilot, the ITU-R BS.412 MPX power limiter, the two-band
//! MPX clipper, the RF bandwidth controller and the output delay. The composite needs a
//! 192 kHz output; at lower rates it is only metered.
//!
//! Where its numbers come from is in MECHANICS.md (stereo generator 0x140007af0, MPX power
//! 0x141704fe0 / 0x141705440, control tables sub_1413631e0, sub_141364480, sub_14136bdf0).
//! For sending the composite over a network, see `mpx_transport.rs`.

use crate::dsp::{coef, db_to_lin, pow_db, Biquad, Lr4, RdsEncoder, MPX_RATE, PILOT_HZ, PILOT_STEP_AT_MPX_RATE, RDS_PILOT_CYCLES_PER_BIT};
use crate::meters::{put_max, set, StationMeters};
use crate::params::StationConfig;
use std::f32::consts::PI;

/// MPX power as the program measures it (CMpxPowerCalc, fn 0x141704fe0): composite =
/// 0.455 (L+R) + 0.455 (L-R) x carrier + pilot, squared and averaged, then
/// dBr = 10 log10(mean square) + 14.9342 (fn 0x141705440; 0 dBr = 19 kHz deviation, BS.412).
pub const MPX_POWER_AUDIO_SCALE: f32 = 0.455;
/// Stereo generator control ranges from the program's control table (sub_1413631e0):
/// pilot level 0..20 % (default 9.0, constant 0x141c52ea8), de-modulated clip 100..150 %.
pub const PILOT_MAX_PCT: f32 = 20.0;
pub const DEMOD_CLIP_MAX_PCT: f32 = 150.0;
/// RDS level control (sub_14136bdf0, rds_level): scale 10, 0..150 -> 0..15.0 %, default 40 = 4.0 %.
pub const RDS_LEVEL_MAX_PCT: f32 = 15.0;
const AUTO_PILOT_SENSE_DB_PER_STEP: f32 = 0.2;
pub const MPX_POWER_OFFSET_DB: f32 = 14.9342;

pub struct MpxGenerator {
    fs: f32,
    rds: RdsEncoder,
    pilot_phase: f32,
    mono_lp: Biquad,
    mpx_split: Lr4,
    rfbw: [Biquad; 2],
    mpx_delay: Vec<f32>,
    mpx_dpos: usize,
    // Auto Pilot detector: mid and side power
    ap_m: f32,
    ap_s: f32,
    ap_mono: bool,
    // BS.412 power meter and limiter
    pw_ms: f32,
    pw_gr: f32,
    acc_mpx: f32,
}

fn delay_line(cfg: &StationConfig, fs: f32) -> Vec<f32> {
    vec![0.0; ((cfg.mpx_out_delay_ms.clamp(0.0, 1000.0) * 0.001 * fs) as usize).max(1)]
}

impl MpxGenerator {
    pub fn new(fs: f32, cfg: &StationConfig) -> Self {
        let mut rfbw = [Biquad::default(); 2];
        rfbw[0].lowpass(fs, 56_000.0, 0.541);
        rfbw[1].lowpass(fs, 56_000.0, 1.307);
        let mut mono_lp = Biquad::default();
        mono_lp.lowpass(fs, cfg.mono_bass_hz, 0.707);
        MpxGenerator {
            fs,
            rds: RdsEncoder::new(fs, cfg.rds.clone()),
            pilot_phase: 0.0,
            mono_lp,
            mpx_split: Lr4::new(fs, 2200.0),
            rfbw,
            mpx_delay: delay_line(cfg, fs),
            mpx_dpos: 0,
            ap_m: 1e-9,
            ap_s: 1e-9,
            ap_mono: false,
            pw_ms: 0.0,
            pw_gr: 0.0,
            acc_mpx: 0.0,
        }
    }

    /// Follow a settings change (`old` is what it ran with until now).
    pub fn apply(&mut self, old: &StationConfig, cfg: &StationConfig) {
        if cfg.rds != old.rds {
            self.rds.set(cfg.rds.clone());
        }
        if cfg.mono_bass_hz != old.mono_bass_hz {
            self.mono_lp.lowpass(self.fs, cfg.mono_bass_hz.clamp(30.0, 300.0), 0.707);
        }
        if cfg.mpx_out_delay_ms != old.mpx_out_delay_ms {
            self.mpx_delay = delay_line(cfg, self.fs);
            self.mpx_dpos = 0;
        }
    }

    /// One sample of processed FM audio in, one composite sample out (None when the output rate
    /// is too low for a composite: then only the meters run).
    #[inline]
    pub fn process(&mut self, c: &StationConfig, pl: f32, pr: f32) -> Option<f32> {
        let (mut pl, mut pr) = (pl, pr);
        // de-modulated clip threshold: limit the L/R peaks the receiver will see
        // (range 100..150 %, default 150 = no clipping, per the program's control table)
        if c.demod_clip_pct < DEMOD_CLIP_MAX_PCT {
            let t = (c.demod_clip_pct / 100.0).clamp(1.0, 1.5);
            pl = pl.clamp(-t, t);
            pr = pr.clamp(-t, t);
        }
        let mut mid = 0.5 * (pl + pr);
        let mut side = 0.5 * (pl - pr);
        // mono bass: no L-R below the chosen frequency
        if c.mono_bass {
            side -= self.mono_lp.run(side);
        }
        // auto pilot: drop the pilot for mono material
        let a = coef(1000.0, self.fs);
        self.ap_m = a * self.ap_m + (1.0 - a) * mid * mid;
        self.ap_s = a * self.ap_s + (1.0 - a) * side * side;
        if c.auto_pilot {
            let rel = pow_db(self.ap_s) - pow_db(self.ap_m);
            // Stereo Sense -20..+100 (0 = default); each step moves the threshold 0.2 dB (estimated)
            let thr = -30.0 - AUTO_PILOT_SENSE_DB_PER_STEP * c.auto_pilot_sense_db;
            if self.ap_mono && rel > thr + 3.0 {
                self.ap_mono = false;
            } else if !self.ap_mono && rel < thr {
                self.ap_mono = true;
            }
        } else {
            self.ap_mono = false;
        }
        let stereo = c.stereo && !self.ap_mono;
        if !stereo {
            side = 0.0;
        }
        // BS.412 MPX power limit (60 s integration of the composite's audio power)
        let pa = coef(60_000.0, self.fs);
        // composite power: audio at 2 x 0.455 = 0.91 of full scale, the L-R carrier averages
        // to half power, plus the pilot sine's half power
        let pil = if c.stereo_gen && stereo { (c.pilot_pct / 100.0).clamp(0.0, PILOT_MAX_PCT / 100.0) } else { 0.0 };
        let k = 2.0 * MPX_POWER_AUDIO_SCALE;
        let p_inst = k * k * (mid * mid + 0.5 * side * side) + 0.5 * pil * pil;
        self.pw_ms = pa * self.pw_ms + (1.0 - pa) * p_inst;
        if c.power_limit {
            let dbr = 10.0 * self.pw_ms.max(1e-12).log10() + MPX_POWER_OFFSET_DB - self.pw_gr;
            let want = (dbr - c.power_limit_dbr).max(0.0);
            let a = coef(if want > self.pw_gr { 2000.0 } else { 5000.0 }, self.fs);
            self.pw_gr = a * self.pw_gr + (1.0 - a) * want;
            let g = db_to_lin(-self.pw_gr);
            mid *= g;
            side *= g;
        } else {
            self.pw_gr = 0.0;
        }
        // stereo generator: 19 kHz pilot, L-R on 2x the pilot phase, RDS on 3x
        let step = if self.fs == MPX_RATE { PILOT_STEP_AT_MPX_RATE } else { PILOT_HZ / self.fs };
        self.pilot_phase = (self.pilot_phase + step).fract();
        let th = 2.0 * PI * self.pilot_phase;
        let pilot = if c.stereo_gen && stereo { (c.pilot_pct / 100.0).clamp(0.0, PILOT_MAX_PCT / 100.0) } else { 0.0 };
        let rds_inj = if c.stereo_gen && c.rds.enable { (c.rds.injection_pct / 100.0).clamp(0.0, RDS_LEVEL_MAX_PCT / 100.0) } else { 0.0 };
        let reserved_pilot = if c.auto_pilot_mono_headroom { pilot } else { (c.pilot_pct / 100.0).clamp(0.0, PILOT_MAX_PCT / 100.0) };
        let audio_share = 1.0 - reserved_pilot - rds_inj;
        if self.fs >= MPX_RATE * 0.99 && c.stereo_gen {
            let mut comp = mid + side * (2.0 * th).sin();
            if c.mpx_clipper {
                // two-band composite clipper: lows and highs driven separately, then the
                // composite audio is clipped to its share
                let lo = self.mpx_split.run(mid, side);
                let hi = (mid - lo.0, side - lo.1);
                let gl = db_to_lin(c.mpx_clip_lows_db);
                let gh = db_to_lin(c.mpx_clip_highs_db);
                comp = (lo.0 * gl + hi.0 * gh) + (lo.1 * gl + hi.1 * gh) * (2.0 * th).sin();
                comp = comp.clamp(-1.0, 1.0);
            }
            if c.rf_bw_ctrl {
                comp = { let t = self.rfbw[0].run(comp); self.rfbw[1].run(t) };
            }
            let rds = if rds_inj > 0.0 { self.rds.baseband(step / RDS_PILOT_CYCLES_PER_BIT) * (3.0 * th).sin() * rds_inj } else { 0.0 };
            let mut mpx = audio_share * comp + pilot * th.sin() + rds;
            let n = self.mpx_delay.len();
            if n > 1 {
                let d = self.mpx_delay[self.mpx_dpos];
                self.mpx_delay[self.mpx_dpos] = mpx;
                self.mpx_dpos = (self.mpx_dpos + 1) % n;
                mpx = d;
            }
            self.acc_mpx = self.acc_mpx.max(mpx.abs());
            Some(mpx)
        } else {
            // envelope estimate when the rate is too low to build the composite
            self.acc_mpx = self.acc_mpx.max(audio_share * (mid.abs() + side.abs()) + pilot + rds_inj);
            None
        }
    }

    /// Publish block meters (call once per audio block).
    pub fn publish(&mut self, c: &StationConfig, m: &StationMeters) {
        put_max(&m.mpx_peak, self.acc_mpx);
        self.acc_mpx = 0.0;
        set(&m.pilot_pct, if c.fm_core && c.stereo_gen && c.stereo && !self.ap_mono { c.pilot_pct } else { 0.0 });
        set(&m.auto_pilot_mono, if self.ap_mono { 1.0 } else { 0.0 });
        set(&m.mpx_power_dbr, 10.0 * self.pw_ms.max(1e-12).log10() + MPX_POWER_OFFSET_DB);
        set(&m.power_lim_db, self.pw_gr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_gives_pilot_and_rds_only() {
        let mut c = StationConfig::default();
        c.stereo_gen = true;
        c.stereo = true;
        c.auto_pilot = false;
        c.mpx_clipper = false;
        c.power_limit = false;
        let mut g = MpxGenerator::new(MPX_RATE, &c);
        let mut peak = 0.0f32;
        for _ in 0..19_200 {
            peak = peak.max(g.process(&c, 0.0, 0.0).expect("composite at 192 kHz").abs());
        }
        let want = (c.pilot_pct + c.rds.injection_pct) / 100.0;
        assert!(peak <= want + 1e-3 && peak > 0.5 * want, "{peak} vs {want}");
        // at 48 kHz there is no composite, only metering
        let mut g = MpxGenerator::new(48_000.0, &c);
        assert_eq!(g.process(&c, 0.1, 0.1), None);
    }
}
