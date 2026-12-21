//! Constant latency for the host.
//!
//! The FX chain's latency depends on its settings (oversampling, the Limiter's look-ahead).
//! Reporting each change would make hosts restart the plugin while a knob turns, so the plugin
//! reports the most the chain can have ([`FxSettings::max_latency_samples`]) once, and
//! [`LatencyPad`] delays the output by the difference. The DAW then shifts the kick back by
//! the same amount whatever the settings, and it lands on the beat.

use kick_core::FxSettings;

/// A stereo delay line of `max - chain latency` samples. Allocates only in [`LatencyPad::new`].
pub struct LatencyPad {
    buf: Vec<(f32, f32)>,
    pos: usize,
    delay: usize,
    max: usize,
}

impl LatencyPad {
    /// A pad for a chain whose latency is at most `max` samples.
    pub fn new(max: usize) -> Self {
        Self {
            buf: vec![(0.0, 0.0); max + 1],
            pos: 0,
            delay: max,
            max,
        }
    }

    /// The latency reported to the host.
    pub fn total(&self) -> usize {
        self.max
    }

    /// Pads a chain with these settings up to the total.
    pub fn configure(&mut self, fx: &FxSettings, sample_rate: f32) {
        self.delay = self.max.saturating_sub(fx.latency_samples(sample_rate));
    }

    pub fn reset(&mut self) {
        self.buf.fill((0.0, 0.0));
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let n = self.buf.len();
        self.buf[self.pos] = (l, r);
        let out = self.buf[(self.pos + n - self.delay) % n];
        self.pos = (self.pos + 1) % n;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kick_core::{FxChain, Module};

    const SR: f32 = 48_000.0;

    /// Where an impulse comes out of chain + pad.
    fn arrival(fx: &FxSettings) -> usize {
        let mut chain = FxChain::new(SR);
        chain.configure(fx);
        chain.reset();
        let mut pad = LatencyPad::new(FxSettings::max_latency_samples(SR));
        pad.configure(fx, SR);
        let out: Vec<f32> = (0..1000)
            .map(|i| {
                let x = if i == 0 { 0.25 } else { 0.0 };
                let (l, r) = chain.process(x, x);
                pad.process(l, r).0
            })
            .collect();
        (0..out.len())
            .max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs()))
            .unwrap()
    }

    #[test]
    fn total_delay_is_the_same_for_any_settings() {
        let max = FxSettings::max_latency_samples(SR);
        let mut fx = FxSettings::default();
        assert_eq!(arrival(&fx), max, "all modules off");

        // The Limiter below its ceiling is a pure delay.
        fx.set_module_on(Module::Limiter, true);
        fx.limit.ceiling_db = 0.0;
        for lookahead in [0.0, 0.0005, 0.002, 0.003] {
            fx.limit.lookahead_s = lookahead;
            assert_eq!(arrival(&fx), max, "look-ahead {lookahead}");
        }
        // With the Clipper oversampling too, the impulse response's peak is at the rounded
        // group delay (within one sample).
        fx.set_module_on(Module::Clipper, true);
        fx.clip.gain_db = -12.0;
        for os in [2, 4, 8] {
            fx.clip.oversample = os;
            assert!(arrival(&fx).abs_diff(max) <= 1, "{os}x: {}", arrival(&fx));
        }
    }

    #[test]
    fn pad_delays_by_exactly_its_delay() {
        let mut pad = LatencyPad::new(10);
        pad.delay = 3;
        let out: Vec<f32> = (0..8).map(|i| pad.process(i as f32, 0.0).0).collect();
        assert_eq!(out, [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0]);
        pad.delay = 0;
        assert_eq!(pad.process(9.0, 0.0).0, 9.0);
    }
}
