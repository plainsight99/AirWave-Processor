//! Audience-measurement watermark slot, self-contained so it can be lifted into other code.
//!
//! Broadcast watermarks (the audience-measurement codes some markets require) are produced by
//! encoders their owners license to stations; their algorithms are secret and every encoder
//! carries a station-specific licence id. This module therefore holds no watermark algorithm.
//! It defines the place one plugs into: implement [`WatermarkEncoder`] around the vendor's
//! licensed SDK and put it in a [`WatermarkSlot`]. The station's audio passes through the slot
//! before the processing paths, so every output carries the code.
//!
//! The file depends on nothing but `std`.

// An importable library: this app doesn't call every function in it.
#![allow(dead_code)]

/// What an encoder reports about itself.
#[derive(Clone, Debug, PartialEq)]
pub enum WatermarkStatus {
    /// No encoder in the slot, or the slot is switched off: audio passes unchanged.
    Bypassed,
    /// Encoding; `detail` is the vendor's own status text (licence, station id...).
    Encoding { detail: String },
    /// The encoder is present but can't encode (licence missing, wrong sample rate...).
    Fault { reason: String },
}

/// A watermark encoder, working sample by sample on a stereo signal at a fixed rate.
///
/// Implement this around a licensed vendor SDK. `process` runs on the audio thread: it must
/// not block, allocate or lock.
pub trait WatermarkEncoder: Send {
    /// A short name for the screen, such as the vendor and product.
    fn name(&self) -> &str;
    /// Called before the first sample and whenever the sample rate changes.
    fn prepare(&mut self, sample_rate: f32);
    /// Encode one stereo sample.
    fn process(&mut self, l: f32, r: f32) -> (f32, f32);
    /// Delay the encoder adds, in samples (for keeping other outputs aligned).
    fn latency_samples(&self) -> usize {
        0
    }
    fn status(&self) -> WatermarkStatus;
}

/// The place in the signal chain an encoder plugs into. Empty by default.
#[derive(Default)]
pub struct WatermarkSlot {
    encoder: Option<Box<dyn WatermarkEncoder>>,
    enabled: bool,
    sample_rate: f32,
}

impl WatermarkSlot {
    pub fn new(sample_rate: f32) -> Self {
        WatermarkSlot { encoder: None, enabled: false, sample_rate }
    }

    /// Put an encoder in the slot (replacing any earlier one) and switch it on.
    pub fn install(&mut self, mut encoder: Box<dyn WatermarkEncoder>) {
        encoder.prepare(self.sample_rate);
        self.encoder = Some(encoder);
        self.enabled = true;
    }

    /// Take the encoder out; audio passes unchanged afterwards.
    pub fn remove(&mut self) -> Option<Box<dyn WatermarkEncoder>> {
        self.enabled = false;
        self.encoder.take()
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate != self.sample_rate {
            self.sample_rate = sample_rate;
            if let Some(e) = self.encoder.as_mut() {
                e.prepare(sample_rate);
            }
        }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        match self.encoder.as_mut() {
            Some(e) if self.enabled => e.process(l, r),
            _ => (l, r),
        }
    }

    pub fn latency_samples(&self) -> usize {
        match &self.encoder {
            Some(e) if self.enabled => e.latency_samples(),
            _ => 0,
        }
    }

    pub fn status(&self) -> WatermarkStatus {
        match &self.encoder {
            Some(e) if self.enabled => e.status(),
            _ => WatermarkStatus::Bypassed,
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.encoder.as_deref().map(|e| e.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in encoder for the tests: halves the signal and counts samples.
    struct Halver {
        n: usize,
        rate: f32,
    }
    impl WatermarkEncoder for Halver {
        fn name(&self) -> &str {
            "test"
        }
        fn prepare(&mut self, sample_rate: f32) {
            self.rate = sample_rate;
        }
        fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
            self.n += 1;
            (l * 0.5, r * 0.5)
        }
        fn latency_samples(&self) -> usize {
            3
        }
        fn status(&self) -> WatermarkStatus {
            WatermarkStatus::Encoding { detail: format!("{} samples at {} Hz", self.n, self.rate) }
        }
    }

    #[test]
    fn empty_slot_passes_audio_unchanged() {
        let mut s = WatermarkSlot::new(48_000.0);
        assert_eq!(s.process(0.3, -0.2), (0.3, -0.2));
        assert_eq!(s.status(), WatermarkStatus::Bypassed);
        assert_eq!(s.latency_samples(), 0);
    }

    #[test]
    fn installed_encoder_runs_and_can_be_switched_off() {
        let mut s = WatermarkSlot::new(48_000.0);
        s.install(Box::new(Halver { n: 0, rate: 0.0 }));
        assert_eq!(s.process(0.4, -0.4), (0.2, -0.2));
        assert_eq!(s.latency_samples(), 3);
        assert_eq!(s.status(), WatermarkStatus::Encoding { detail: "1 samples at 48000 Hz".into() });
        s.set_enabled(false);
        assert_eq!(s.process(0.4, -0.4), (0.4, -0.4));
        assert!(s.remove().is_some());
        assert_eq!(s.name(), None);
    }
}
