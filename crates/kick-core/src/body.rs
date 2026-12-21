//! Body layer: an oscillator whose pitch falls from `start_hz` to `end_hz`, shaped by an
//! amplitude envelope and a tanh drive. The core of the kick.

use crate::dsp::drive;
use std::f32::consts::TAU;

/// Attack time of the amplitude envelope. Short, but long enough to avoid a click.
pub(crate) const ATTACK_SECONDS: f32 = 0.0005;
/// Level at which a layer counts as finished (about -80 dB).
pub(crate) const END_LEVEL: f32 = 1.0e-4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wave {
    #[default]
    Sine,
    Triangle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyParams {
    pub wave: Wave,
    /// Pitch at the start of the hit, in Hz.
    pub start_hz: f32,
    /// Pitch the sweep settles on, in Hz.
    pub end_hz: f32,
    /// Time constant of the exponential pitch sweep, in seconds.
    pub sweep_s: f32,
    /// Shape of the pitch drop, 0.0..=1.0. 0.5 is a plain exponential; higher values hold
    /// the high pitch longer (rounder, punchier), lower values drop faster (snappier).
    pub curve: f32,
    /// Time constant of the exponential amplitude decay, in seconds.
    pub decay_s: f32,
    /// Drive amount, 0.0 (clean) to 1.0 (heavy saturation).
    pub drive: f32,
}

impl Default for BodyParams {
    fn default() -> Self {
        Self {
            wave: Wave::Sine,
            start_hz: 460.0,
            end_hz: 45.0,
            sweep_s: 0.028,
            curve: 0.5,
            decay_s: 0.22,
            drive: 0.3,
        }
    }
}

impl BodyParams {
    /// Pitch of the body, in Hz, `t` seconds after the trigger.
    #[inline]
    pub fn pitch_hz(&self, t: f32) -> f32 {
        let sweep = (-t / self.sweep_s.max(1.0e-4)).exp();
        // curve 0.5 -> exponent 1 (plain exponential); 0.0 -> 2 (faster), 1.0 -> 0.5 (slower)
        let exponent = 4f32.powf(0.5 - self.curve.clamp(0.0, 1.0));
        self.end_hz + (self.start_hz - self.end_hz) * sweep.powf(exponent)
    }

    /// Amplitude envelope (0.0..=1.0) `t` seconds after the trigger, before drive.
    #[inline]
    pub fn amp(&self, t: f32) -> f32 {
        let attack = (t / ATTACK_SECONDS).min(1.0);
        attack * (-t / self.decay_s.max(1.0e-3)).exp()
    }

    /// Time until the envelope is down to about -80 dB.
    pub fn length_seconds(&self) -> f32 {
        self.decay_s.max(1.0e-3) * (1.0 / END_LEVEL).ln()
    }
}

/// Triangle with the same phase as `sin`: starts at 0, peaks at a quarter cycle.
#[inline]
fn triangle(phase: f32) -> f32 {
    let p = (phase + 0.75).fract();
    4.0 * (p - 0.5).abs() - 1.0
}

/// Renders the body from the trigger into `out` (as many samples as fit).
pub fn render_body(p: &BodyParams, sample_rate: f32, out: &mut [f32]) {
    let dt = 1.0 / sample_rate;
    let mut phase = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 * dt;
        let osc = match p.wave {
            Wave::Sine => (phase * TAU).sin(),
            Wave::Triangle => triangle(phase),
        };
        *s = drive(osc * p.amp(t), p.drive);
        phase += p.pitch_hz(t) * dt;
        phase -= phase.floor();
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    /// Average frequency between rising zero crossings.
    pub(crate) fn measured_hz(signal: &[f32], sample_rate: f32) -> f32 {
        let crossings: Vec<usize> = signal
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0)
            .map(|(i, _)| i)
            .collect();
        assert!(crossings.len() >= 2, "not enough cycles to measure");
        let span = (crossings[crossings.len() - 1] - crossings[0]) as f32;
        (crossings.len() - 1) as f32 * sample_rate / span
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::measured_hz;
    use super::*;

    const SR: f32 = 48_000.0;

    fn render(p: &BodyParams, seconds: f32) -> Vec<f32> {
        let mut out = vec![0.0; (seconds * SR) as usize];
        render_body(p, SR, &mut out);
        out
    }

    #[test]
    fn pitch_settles_on_end_frequency() {
        for wave in [Wave::Sine, Wave::Triangle] {
            let p = BodyParams {
                wave,
                drive: 0.0,
                decay_s: 2.0,
                ..Default::default()
            };
            let out = render(&p, 1.0);
            let hz = measured_hz(&out[(0.5 * SR) as usize..], SR);
            assert!((hz - p.end_hz).abs() < 0.5, "{wave:?}: {hz} Hz");
        }
    }

    #[test]
    fn pitch_starts_high() {
        let p = BodyParams {
            drive: 0.0,
            sweep_s: 0.2,
            ..Default::default()
        };
        let hz = measured_hz(&render(&p, 0.02), SR);
        assert!(hz > 300.0, "{hz} Hz");
    }

    #[test]
    fn curve_changes_how_fast_pitch_falls() {
        let at = |curve| {
            BodyParams {
                curve,
                ..Default::default()
            }
            .pitch_hz(0.03)
        };
        assert!(at(0.0) < at(0.5) && at(0.5) < at(1.0));
        for curve in [0.0, 0.5, 1.0] {
            let p = BodyParams {
                curve,
                ..Default::default()
            };
            assert!((p.pitch_hz(0.0) - p.start_hz).abs() < 1e-3);
            assert!((p.pitch_hz(2.0) - p.end_hz).abs() < 0.1);
        }
    }

    #[test]
    fn output_is_finite_and_bounded() {
        for wave in [Wave::Sine, Wave::Triangle] {
            for drive in [0.0, 0.5, 1.0] {
                for start_hz in [20.0, 460.0, 2000.0] {
                    let p = BodyParams {
                        wave,
                        start_hz,
                        drive,
                        ..Default::default()
                    };
                    let out = render(&p, 0.5);
                    assert!(out.iter().all(|s| s.is_finite()));
                    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                    assert!(peak <= 1.0 + 1e-4, "peak {peak}");
                    assert!(peak > 0.5, "too quiet: {peak}");
                }
            }
        }
    }

    #[test]
    fn triangle_is_in_phase_with_sine() {
        assert_eq!(triangle(0.0), 0.0);
        assert!((triangle(0.25) - 1.0).abs() < 1e-6);
        assert!(triangle(0.5).abs() < 1e-6);
        assert!((triangle(0.75) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn length_reaches_minus_80_db() {
        let p = BodyParams::default();
        assert!(p.amp(p.length_seconds()) <= END_LEVEL * 1.001);
    }
}
