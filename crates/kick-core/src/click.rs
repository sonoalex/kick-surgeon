//! Click layer: the transient on top of the body. A filtered noise burst or a short sine
//! blip, with its own decay, high-pass and stereo width.

use crate::body::{ATTACK_SECONDS, END_LEVEL};
use crate::dsp::{Noise, Svf, BUTTERWORTH_Q};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClickSource {
    /// Noise through a low-pass at `tone_hz`.
    #[default]
    Noise,
    /// A sine at `tone_hz`.
    Blip,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClickParams {
    pub source: ClickSource,
    /// Low-pass cutoff (noise) or frequency (blip), in Hz.
    pub tone_hz: f32,
    /// Time constant of the exponential decay, in seconds.
    pub decay_s: f32,
    /// Start of the click relative to the body, in seconds. Negative: the click leads and
    /// the body starts later.
    pub offset_s: f32,
    /// High-pass cutoff, in Hz.
    pub hp_hz: f32,
    /// Stereo width, 0.0 (mono) to 1.0. Noise only; the blip is always mono.
    pub width: f32,
}

impl Default for ClickParams {
    fn default() -> Self {
        // The mockup's values.
        Self {
            source: ClickSource::Noise,
            tone_hz: 4200.0,
            decay_s: 0.009,
            offset_s: 0.0015,
            hp_hz: 1100.0,
            width: 0.2,
        }
    }
}

impl ClickParams {
    /// Time until the envelope is down to about -80 dB.
    pub fn length_seconds(&self) -> f32 {
        ATTACK_SECONDS + self.decay_s.max(1.0e-4) * (1.0 / END_LEVEL).ln()
    }

    #[inline]
    fn amp(&self, t: f32) -> f32 {
        (t / ATTACK_SECONDS).min(1.0) * (-t / self.decay_s.max(1.0e-4)).exp()
    }
}

/// Renders the click from its own start into `left` / `right` (as many samples as fit),
/// overwriting them. The result is normalised to a peak of 1.0, so the layer level is the
/// click's peak level whatever the tone and filters.
pub fn render_click(p: &ClickParams, sample_rate: f32, left: &mut [f32], right: &mut [f32]) {
    let n = left.len().min(right.len());
    let dt = 1.0 / sample_rate;
    let width = p.width.clamp(0.0, 1.0);

    match p.source {
        ClickSource::Noise => {
            // Mid and side from independent noise, each band-limited the same way.
            let mut mid_noise = Noise::new(0x1234_5678);
            let mut side_noise = Noise::new(0x0bad_cafe);
            let mut mid_lp = Svf::new(p.tone_hz, BUTTERWORTH_Q, sample_rate);
            let mut side_lp = Svf::new(p.tone_hz, BUTTERWORTH_Q, sample_rate);
            let mut mid_hp = Svf::new(p.hp_hz, BUTTERWORTH_Q, sample_rate);
            let mut side_hp = Svf::new(p.hp_hz, BUTTERWORTH_Q, sample_rate);
            for i in 0..n {
                let env = p.amp(i as f32 * dt);
                let mid = mid_hp.highpass(mid_lp.lowpass(mid_noise.sample())) * env;
                let side = side_hp.highpass(side_lp.lowpass(side_noise.sample())) * env * width;
                left[i] = mid + side;
                right[i] = mid - side;
            }
        }
        ClickSource::Blip => {
            let freq = p.tone_hz.min(0.45 * sample_rate);
            let mut hp = Svf::new(p.hp_hz, BUTTERWORTH_Q, sample_rate);
            for i in 0..n {
                let t = i as f32 * dt;
                let s = hp.highpass((TAU * freq * t).sin() * p.amp(t));
                left[i] = s;
                right[i] = s;
            }
        }
    }

    let peak = left[..n]
        .iter()
        .chain(&right[..n])
        .fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 1.0e-9 {
        let g = 1.0 / peak;
        for s in left[..n].iter_mut().chain(right[..n].iter_mut()) {
            *s *= g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn render(p: &ClickParams) -> (Vec<f32>, Vec<f32>) {
        let n = (p.length_seconds() * SR) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        render_click(p, SR, &mut l, &mut r);
        (l, r)
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn noise_click_is_short_bounded_and_decays() {
        let p = ClickParams::default();
        let (l, r) = render(&p);
        assert!(l.iter().chain(&r).all(|s| s.is_finite()));
        let p0 = peak(&l).max(peak(&r));
        assert!((p0 - 1.0).abs() < 1e-6, "peak {p0}");
        assert!(peak(&l[l.len() * 9 / 10..]) < 1e-3);
    }

    #[test]
    fn width_zero_is_mono_and_width_spreads() {
        let mono = ClickParams {
            width: 0.0,
            ..Default::default()
        };
        let (l, r) = render(&mono);
        assert_eq!(l, r);

        let wide = ClickParams {
            width: 1.0,
            ..Default::default()
        };
        let (l, r) = render(&wide);
        let side: f32 = l.iter().zip(&r).map(|(a, b)| (a - b).abs()).sum();
        assert!(side > 1.0);
    }

    #[test]
    fn blip_has_its_tone() {
        let p = ClickParams {
            source: ClickSource::Blip,
            tone_hz: 3000.0,
            decay_s: 0.02,
            hp_hz: 20.0,
            ..Default::default()
        };
        let (l, r) = render(&p);
        assert_eq!(l, r);
        let hz = crate::body::tests_support::measured_hz(&l[..(0.02 * SR) as usize], SR);
        assert!((hz - 3000.0).abs() < 30.0, "{hz}");
    }

    #[test]
    fn deterministic() {
        let p = ClickParams::default();
        assert_eq!(render(&p), render(&p));
    }
}
