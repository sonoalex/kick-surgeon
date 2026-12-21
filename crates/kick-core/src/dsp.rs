//! Small DSP building blocks shared by the layers.

use std::f32::consts::PI;

/// Tanh saturation, normalised so a full-scale sine keeps about the same peak.
#[inline]
pub fn drive(x: f32, amount: f32) -> f32 {
    let amount = amount.clamp(0.0, 1.0);
    if amount <= 0.0 {
        return x;
    }
    let gain = 1.0 + amount * 9.0;
    (x * gain).tanh() / gain.tanh()
}

/// Tanh by a [7/6] Padé approximant: within 1e-4 of `tanh` (−80 dB) and faster. Used
/// at oversampled rates in the FX chain.
#[inline]
pub fn fast_tanh(x: f32) -> f32 {
    // Past this the approximant reaches 1 (and would overshoot).
    const LIMIT: f32 = 4.97;
    let x = x.clamp(-LIMIT, LIMIT);
    let x2 = x * x;
    let num = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let den = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    num / den
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn gain_to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-9).log10()
}

/// State-variable filter (Zavalishin's topology-preserving transform): stable at any
/// cutoff, with simultaneous low-, band- and high-pass outputs.
#[derive(Debug, Clone, Copy)]
pub struct Svf {
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    ic1: f32,
    ic2: f32,
}

/// Q of a Butterworth 2-pole section.
pub const BUTTERWORTH_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

impl Svf {
    pub fn new(cutoff_hz: f32, q: f32, sample_rate: f32) -> Self {
        let cutoff = cutoff_hz.clamp(5.0, 0.49 * sample_rate);
        let g = (PI * cutoff / sample_rate).tan();
        let k = 1.0 / q.max(0.05);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        Self {
            k,
            a1,
            a2,
            a3,
            ic1: 0.0,
            ic2: 0.0,
        }
    }

    /// Returns (low-pass, band-pass, high-pass).
    #[inline]
    pub fn tick(&mut self, x: f32) -> (f32, f32, f32) {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        (v2, v1, x - self.k * v1 - v2)
    }

    #[inline]
    pub fn lowpass(&mut self, x: f32) -> f32 {
        self.tick(x).0
    }

    #[inline]
    pub fn highpass(&mut self, x: f32) -> f32 {
        self.tick(x).2
    }
}

/// One-pole low-pass (6 dB/oct).
#[derive(Debug, Clone, Copy)]
pub struct OnePole {
    a: f32,
    z: f32,
}

impl OnePole {
    pub fn new(cutoff_hz: f32, sample_rate: f32) -> Self {
        let cutoff = cutoff_hz.clamp(1.0, 0.49 * sample_rate);
        Self {
            a: 1.0 - (-2.0 * PI * cutoff / sample_rate).exp(),
            z: 0.0,
        }
    }

    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        self.z += self.a * (x - self.z);
        self.z
    }
}

/// Deterministic white noise (xorshift32), uniform in [-1, 1).
#[derive(Debug, Clone, Copy)]
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    #[inline]
    pub fn sample(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_tanh_is_close() {
        for i in -2000..=2000 {
            let x = i as f32 * 0.005;
            assert!((fast_tanh(x) - x.tanh()).abs() < 1e-4, "{x}");
        }
    }

    const SR: f32 = 48_000.0;

    fn sine_gain(freq: f32, mut filter: impl FnMut(f32) -> f32) -> f32 {
        let n = (SR * 0.5) as usize;
        let mut peak = 0.0f32;
        for i in 0..n {
            let y = filter((2.0 * PI * freq * i as f32 / SR).sin());
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn svf_lowpass_and_highpass() {
        let mut lp = Svf::new(1000.0, BUTTERWORTH_Q, SR);
        assert!((sine_gain(100.0, |x| lp.lowpass(x)) - 1.0).abs() < 0.02);
        let mut lp = Svf::new(1000.0, BUTTERWORTH_Q, SR);
        assert!(sine_gain(10_000.0, |x| lp.lowpass(x)) < 0.02);
        let mut lp = Svf::new(1000.0, BUTTERWORTH_Q, SR);
        assert!((sine_gain(1000.0, |x| lp.lowpass(x)) - BUTTERWORTH_Q).abs() < 0.02);

        let mut hp = Svf::new(1000.0, BUTTERWORTH_Q, SR);
        assert!(sine_gain(100.0, |x| hp.highpass(x)) < 0.02);
        let mut hp = Svf::new(1000.0, BUTTERWORTH_Q, SR);
        assert!((sine_gain(10_000.0, |x| hp.highpass(x)) - 1.0).abs() < 0.02);
    }

    #[test]
    fn one_pole_lowpass() {
        let mut lp = OnePole::new(1000.0, SR);
        assert!(sine_gain(10_000.0, |x| lp.tick(x)) < 0.15);
        let mut lp = OnePole::new(1000.0, SR);
        assert!(sine_gain(50.0, |x| lp.tick(x)) > 0.99);
    }

    #[test]
    fn noise_is_deterministic_and_bounded() {
        let mut a = Noise::new(7);
        let mut b = Noise::new(7);
        let mut mean = 0.0;
        for _ in 0..10_000 {
            let x = a.sample();
            assert_eq!(x, b.sample());
            assert!((-1.0..=1.0).contains(&x));
            mean += x / 10_000.0;
        }
        assert!(mean.abs() < 0.05);
    }

    #[test]
    fn drive_is_neutral_at_zero_and_keeps_peak() {
        assert_eq!(drive(0.3, 0.0), 0.3);
        assert!((drive(1.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((drive(-1.0, 0.5) + 1.0).abs() < 1e-6);
    }
}
