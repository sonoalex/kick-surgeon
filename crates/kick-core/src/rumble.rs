//! Rumble layer: the techno tail. The raw body goes through a reverb, a drive and a steep
//! low-pass, and is ducked under the body so it swells in after the hit.
//!
//! The reverb is a 4-line feedback delay network (Householder feedback matrix) with damping
//! in the loop; the three spaces differ in line lengths and damping.

use crate::dsp::{drive, OnePole, Svf, BUTTERWORTH_Q};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Space {
    Room,
    #[default]
    Hall,
    Plate,
}

impl Space {
    /// Delay line lengths in milliseconds (mutually prime-ish) and damping cutoff in Hz.
    fn design(self) -> ([f32; 4], f32) {
        match self {
            Space::Room => ([11.3, 13.7, 17.9, 21.1], 4000.0),
            Space::Hall => ([29.7, 37.1, 41.1, 47.9], 3000.0),
            Space::Plate => ([7.1, 9.3, 11.9, 14.3], 8000.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RumbleParams {
    pub space: Space,
    /// How much body goes into the reverb, 0.0..=1.0. 0 silences the layer.
    pub send: f32,
    /// Reverb time (RT60), in seconds.
    pub decay_s: f32,
    /// Drive after the reverb, 0.0..=1.0.
    pub drive: f32,
    /// Low-pass cutoff (24 dB/oct), in Hz.
    pub lowpass_hz: f32,
    /// How far the rumble is pushed down while the body sounds, 0.0..=1.0.
    pub duck: f32,
    /// How fast the ducking lets go, in seconds.
    pub release_s: f32,
}

impl Default for RumbleParams {
    fn default() -> Self {
        // The mockup's values.
        Self {
            space: Space::Hall,
            send: 0.42,
            decay_s: 1.8,
            drive: 0.6,
            lowpass_hz: 180.0,
            duck: 0.8,
            release_s: 0.12,
        }
    }
}

impl RumbleParams {
    /// How long the tail lasts after its input stops (down to about -80 dB).
    pub fn tail_seconds(&self) -> f32 {
        self.decay_s.max(0.05) * 80.0 / 60.0
    }
}

/// Renders the rumble for the raw body `input` into `out` (same length).
pub fn render_rumble(p: &RumbleParams, sample_rate: f32, input: &[f32], out: &mut [f32]) {
    let n = input.len().min(out.len());
    if p.send <= 0.0 {
        out[..n].fill(0.0);
        return;
    }

    let (delays_ms, damping_hz) = p.space.design();
    let rt60 = p.decay_s.max(0.05);
    let mut lines: Vec<Vec<f32>> = delays_ms
        .iter()
        .map(|ms| vec![0.0; ((ms * 0.001 * sample_rate) as usize).max(1)])
        .collect();
    // Per-line feedback gain for the requested RT60: -60 dB after rt60 seconds.
    let gains: Vec<f32> = delays_ms
        .iter()
        .map(|ms| 10f32.powf(-3.0 * ms * 0.001 / rt60))
        .collect();
    let mut damping: Vec<OnePole> = (0..4)
        .map(|_| OnePole::new(damping_hz, sample_rate))
        .collect();
    let mut pos = [0usize; 4];

    let drive_amount = p.drive.clamp(0.0, 1.0);
    let mut lp1 = Svf::new(p.lowpass_hz, BUTTERWORTH_Q, sample_rate);
    let mut lp2 = Svf::new(p.lowpass_hz, BUTTERWORTH_Q, sample_rate);

    let release = (-1.0 / (p.release_s.max(0.001) * sample_rate)).exp();
    let mut follower = 0.0f32;
    let duck = p.duck.clamp(0.0, 1.0);
    // The reverb output is much quieter than its input; bring the tail up to a usable level.
    let makeup = 4.0;

    for i in 0..n {
        let x = input[i] * p.send;

        // FDN: read the lines, mix through a Householder matrix, write back with input.
        let mut taps = [0.0f32; 4];
        for (k, tap) in taps.iter_mut().enumerate() {
            *tap = lines[k][pos[k]];
        }
        let sum: f32 = taps.iter().sum::<f32>() * 0.5;
        for k in 0..4 {
            let fed = damping[k].tick((taps[k] - sum) * gains[k]);
            lines[k][pos[k]] = fed + x;
            pos[k] = (pos[k] + 1) % lines[k].len();
        }
        let wet = (taps[0] + taps[1] + taps[2] + taps[3]) * 0.25 * makeup;

        let shaped = lp2.lowpass(lp1.lowpass(drive(wet, drive_amount)));

        // Duck under the body: instant attack, exponential release.
        follower = input[i].abs().max(follower * release);
        out[i] = shaped * (1.0 - duck * follower.min(1.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::{render_body, BodyParams};

    const SR: f32 = 48_000.0;

    fn body(seconds: f32) -> Vec<f32> {
        let mut b = vec![0.0; (seconds * SR) as usize];
        render_body(&BodyParams::default(), SR, &mut b);
        b
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    fn render(p: &RumbleParams, input: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0; input.len()];
        render_rumble(p, SR, input, &mut out);
        out
    }

    #[test]
    fn no_send_is_silent() {
        let p = RumbleParams {
            send: 0.0,
            ..Default::default()
        };
        assert!(render(&p, &body(0.5)).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn tail_outlasts_the_body_and_decays() {
        let out = render(&RumbleParams::default(), &body(3.0));
        assert!(out.iter().all(|s| s.is_finite()));
        let mid = rms(&out[(0.6 * SR) as usize..(0.9 * SR) as usize]);
        let late = rms(&out[(2.6 * SR) as usize..]);
        assert!(mid > 0.01, "tail too quiet: {mid}");
        assert!(late < mid * 0.2, "tail does not decay: {late} vs {mid}");
    }

    #[test]
    fn ducking_holds_the_rumble_down_during_the_hit() {
        let input = body(1.0);
        let window = (0.02 * SR) as usize..(0.08 * SR) as usize;
        let ducked = render(&RumbleParams::default(), &input);
        let open = render(
            &RumbleParams {
                duck: 0.0,
                ..Default::default()
            },
            &input,
        );
        assert!(rms(&ducked[window.clone()]) < rms(&open[window]) * 0.6);
    }

    #[test]
    fn lowpass_keeps_it_in_the_sub() {
        // Energy above the cutoff is mostly gone: compare a 2nd-difference (high-frequency
        // weighted) measure against the signal itself.
        let out = render(&RumbleParams::default(), &body(1.5));
        let tail = &out[(0.3 * SR) as usize..];
        let diff: Vec<f32> = tail.windows(2).map(|w| w[1] - w[0]).collect();
        // A 180 Hz low-pass at 48 kHz: sample-to-sample change is small relative to level.
        assert!(
            rms(&diff) < rms(tail) * 0.05,
            "{} vs {}",
            rms(&diff),
            rms(tail)
        );
    }

    #[test]
    fn spaces_differ() {
        let input = body(1.0);
        let room = render(
            &RumbleParams {
                space: Space::Room,
                ..Default::default()
            },
            &input,
        );
        let hall = render(&RumbleParams::default(), &input);
        assert_ne!(room, hall);
    }
}
