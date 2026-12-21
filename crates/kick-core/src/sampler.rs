//! Sample layers (Kick tab): each slot places a sample on the kick's timeline and shapes it.
//!
//! Per layer, in order: read from `trim` at a speed set by the sample rate and `pitch`
//! (varispeed: pitch also changes length) → fade in / out → volume → high-pass → low-pass →
//! drive → stereo width.

use crate::dsp::{db_to_gain, drive, Svf, BUTTERWORTH_Q};
use crate::sample::SampleRef;

/// Number of sample slots in the Kick tab.
pub const SLOTS: usize = 12;
/// Low-pass at or above this is off.
pub const LOWPASS_OFF_HZ: f32 = 20_000.0;
/// High-pass at or below this is off.
pub const HIGHPASS_OFF_HZ: f32 = 10.0;

/// Shape of a fade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FadeCurve {
    #[default]
    Linear,
    /// Slow start (x²): fades in late, fades out early.
    Exponential,
    /// Smoothstep.
    SCurve,
    /// Fast start (1 − (1 − x)²).
    Logarithmic,
}

impl FadeCurve {
    /// Gain for a fade position `x` in 0.0..=1.0 (0 silent, 1 full).
    #[inline]
    pub fn gain(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            FadeCurve::Linear => x,
            FadeCurve::Exponential => x * x,
            FadeCurve::SCurve => x * x * (3.0 - 2.0 * x),
            FadeCurve::Logarithmic => 1.0 - (1.0 - x) * (1.0 - x),
        }
    }
}

/// Settings of one sample slot. Times are in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotSettings {
    pub mute: bool,
    pub solo: bool,
    /// Follow the played note (with the kick's other keyed layers).
    pub key_follow: bool,
    /// Where the layer starts on the kick's timeline.
    pub start_s: f32,
    /// How far into the sample playback starts (sample time).
    pub trim_s: f32,
    /// How long the layer lasts on the timeline (output time).
    pub length_s: f32,
    pub fade_in_s: f32,
    pub fade_in_curve: FadeCurve,
    pub fade_out_s: f32,
    pub fade_out_curve: FadeCurve,
    pub volume_db: f32,
    /// Transposition in semitones (varispeed).
    pub pitch_st: f32,
    pub lowpass_hz: f32,
    pub highpass_hz: f32,
    pub drive: f32,
    /// Stereo width: 0 mono, 1 as recorded, up to 2.
    pub width: f32,
}

impl Default for SlotSettings {
    fn default() -> Self {
        Self {
            mute: false,
            solo: false,
            key_follow: false,
            start_s: 0.0,
            trim_s: 0.0,
            length_s: 0.6,
            fade_in_s: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_s: 0.03,
            fade_out_curve: FadeCurve::Exponential,
            volume_db: 0.0,
            pitch_st: 0.0,
            lowpass_hz: LOWPASS_OFF_HZ,
            highpass_hz: HIGHPASS_OFF_HZ,
            drive: 0.0,
            width: 1.0,
        }
    }
}

impl SlotSettings {
    /// Playback speed relative to real time (pitch only; the sample rate is handled apart).
    pub fn speed(&self) -> f32 {
        2f32.powf(self.pitch_st / 12.0)
    }

    /// Output time until the layer ends: the shorter of its length and what the sample has
    /// left after the trim.
    pub fn sounding_s(&self, sample_seconds: f32) -> f32 {
        let left = (sample_seconds - self.trim_s).max(0.0) / self.speed();
        self.length_s.max(0.0).min(left)
    }

    /// Gain of the fades at output time `t` within a layer lasting `len` seconds.
    #[inline]
    pub fn fade_gain(&self, t: f32, len: f32) -> f32 {
        let mut g = 1.0;
        if self.fade_in_s > 0.0 && t < self.fade_in_s {
            g = self.fade_in_curve.gain(t / self.fade_in_s);
        }
        let fade_out = self.fade_out_s.min(len);
        if fade_out > 0.0 && t > len - fade_out {
            g = g.min(self.fade_out_curve.gain((len - t) / fade_out));
        }
        g
    }
}

/// One slot: an optional sample and its settings.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SampleSlot {
    pub sample: Option<SampleRef>,
    pub settings: SlotSettings,
}

impl SampleSlot {
    /// End of the layer on the kick's timeline, in seconds (0 if empty).
    pub fn end_s(&self) -> f32 {
        match &self.sample {
            Some(s) => self.settings.start_s + self.settings.sounding_s(s.seconds()),
            None => 0.0,
        }
    }
}

/// 4-point Hermite read at fractional index `pos` (zero outside the buffer).
#[inline]
fn read(x: &[f32], pos: f64) -> f32 {
    let i = pos.floor() as isize;
    let t = (pos - i as f64) as f32;
    let at = |j: isize| {
        if j < 0 {
            0.0
        } else {
            x.get(j as usize).copied().unwrap_or(0.0)
        }
    };
    let (y0, y1, y2, y3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
    if t == 0.0 {
        return y1;
    }
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

/// Renders one layer and adds it into `left` / `right` (the kick's timeline, from 0).
pub fn add_sample_layer(
    slot: &SampleSlot,
    sample_rate: f32,
    gain: f32,
    left: &mut [f32],
    right: &mut [f32],
) {
    let Some(sample) = &slot.sample else {
        return;
    };
    let s = &slot.settings;
    let len_s = s.sounding_s(sample.seconds());
    if len_s <= 0.0 || gain == 0.0 {
        return;
    }
    let start = (s.start_s.max(0.0) * sample_rate).round() as usize;
    let n = ((len_s * sample_rate) as usize).min(left.len().saturating_sub(start));
    let step = (sample.sample_rate / sample_rate * s.speed()) as f64;
    let first = (s.trim_s.max(0.0) * sample.sample_rate) as f64;
    let vol = db_to_gain(s.volume_db) * gain;

    let use_hp = s.highpass_hz > HIGHPASS_OFF_HZ;
    let use_lp = s.lowpass_hz < LOWPASS_OFF_HZ;
    let mut hp = [Svf::new(s.highpass_hz, BUTTERWORTH_Q, sample_rate); 2];
    let mut lp = [Svf::new(s.lowpass_hz, BUTTERWORTH_Q, sample_rate); 2];
    let width = s.width.clamp(0.0, 2.0);
    let dt = 1.0 / sample_rate;

    for i in 0..n {
        let pos = first + i as f64 * step;
        let g = s.fade_gain(i as f32 * dt, len_s) * vol;
        let mut ch = [read(&sample.left, pos) * g, read(&sample.right, pos) * g];
        for c in 0..2 {
            if use_hp {
                ch[c] = hp[c].highpass(ch[c]);
            }
            if use_lp {
                ch[c] = lp[c].lowpass(ch[c]);
            }
            ch[c] = drive(ch[c], s.drive);
        }
        let mid = (ch[0] + ch[1]) * 0.5;
        let side = (ch[0] - ch[1]) * 0.5 * width;
        left[start + i] += mid + side;
        right[start + i] += mid - side;
    }
}

/// Shift (in seconds, within ±`range_s`) that best lines `layer` up with `reference`: the
/// lag with the highest cross-correlation over the first 50 ms of the reference's hit.
/// Positive: move the layer later.
pub fn best_alignment(reference: &[f32], layer: &[f32], sample_rate: f32, range_s: f32) -> f32 {
    let max_lag = (range_s * sample_rate) as isize;
    let window = ((0.05 * sample_rate) as usize).min(reference.len());
    let at = |x: &[f32], i: isize| {
        if i < 0 {
            0.0
        } else {
            x.get(i as usize).copied().unwrap_or(0.0)
        }
    };
    let mut best = (0isize, f32::MIN);
    for lag in -max_lag..=max_lag {
        let c: f32 = (0..window as isize)
            .map(|i| reference[i as usize] * at(layer, i - lag))
            .sum();
        // Prefer the smallest shift on ties.
        if c > best.1 + 1e-9 || (c >= best.1 - 1e-9 && lag.abs() < best.0.abs()) {
            best = (lag, c);
        }
    }
    best.0 as f32 / sample_rate
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use std::f32::consts::TAU;

    const SR: f32 = 48_000.0;

    fn sine(hz: f32, seconds: f32, sr: f32) -> SampleRef {
        let s: Vec<f32> = (0..(seconds * sr) as usize)
            .map(|i| (TAU * hz * i as f32 / sr).sin())
            .collect();
        Sample::new("sine", sr, s.clone(), s).into()
    }

    fn render(slot: &SampleSlot, seconds: f32) -> (Vec<f32>, Vec<f32>) {
        let n = (seconds * SR) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        add_sample_layer(slot, SR, 1.0, &mut l, &mut r);
        (l, r)
    }

    fn plain(sample: SampleRef) -> SampleSlot {
        SampleSlot {
            sample: Some(sample),
            settings: SlotSettings {
                fade_out_s: 0.0,
                length_s: 3.0,
                ..Default::default()
            },
        }
    }

    #[test]
    fn plain_layer_copies_the_sample() {
        let s = sine(100.0, 0.2, SR);
        let (l, r) = render(&plain(s.clone()), 0.3);
        assert_eq!(&l[..s.len()], &s.left[..]);
        assert_eq!(l, r);
        assert!(l[s.len()..].iter().all(|&v| v == 0.0));
    }

    #[test]
    fn start_trim_and_length_place_the_layer() {
        let s = sine(100.0, 0.5, SR);
        let mut slot = plain(s.clone());
        slot.settings.start_s = 0.1;
        slot.settings.trim_s = 0.05;
        slot.settings.length_s = 0.2;
        let (l, _) = render(&slot, 0.5);
        let start = (0.1 * SR) as usize;
        assert!(l[..start].iter().all(|&v| v == 0.0));
        assert_eq!(l[start], s.left[(0.05 * SR) as usize]);
        let end = start + (0.2 * SR) as usize;
        assert!(l[end..].iter().all(|&v| v == 0.0));
        assert!((slot.end_s() - 0.3).abs() < 1e-6);
    }

    #[test]
    fn pitch_up_an_octave_doubles_frequency_and_halves_length() {
        let s = sine(100.0, 0.4, SR);
        let mut slot = plain(s);
        slot.settings.pitch_st = 12.0;
        assert!((slot.end_s() - 0.2).abs() < 1e-4);
        let (l, _) = render(&slot, 0.4);
        let crossings = l[..(0.1 * SR) as usize]
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        assert!((19..=21).contains(&crossings), "{crossings}");
    }

    #[test]
    fn other_sample_rates_play_at_the_right_pitch() {
        let s = sine(100.0, 0.4, 44_100.0);
        let (l, _) = render(&plain(s), 0.3);
        let crossings = l[..(0.2 * SR) as usize]
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        assert!((19..=21).contains(&crossings), "{crossings}");
    }

    #[test]
    fn fades_shape_the_edges() {
        let ones = Sample::new("dc", SR, vec![1.0; 48_000], vec![1.0; 48_000]).into();
        let mut slot = plain(ones);
        slot.settings.length_s = 0.5;
        slot.settings.fade_in_s = 0.1;
        slot.settings.fade_out_s = 0.1;
        slot.settings.fade_out_curve = FadeCurve::Linear;
        let (l, _) = render(&slot, 0.6);
        assert_eq!(l[0], 0.0);
        assert!((l[(0.05 * SR) as usize] - 0.5).abs() < 1e-3);
        assert!((l[(0.25 * SR) as usize] - 1.0).abs() < 1e-6);
        assert!((l[(0.45 * SR) as usize] - 0.5).abs() < 1e-3);
        assert!(l[(0.5 * SR) as usize - 1] < 0.01);
    }

    #[test]
    fn fade_curves_meet_at_the_ends() {
        for c in [
            FadeCurve::Linear,
            FadeCurve::Exponential,
            FadeCurve::SCurve,
            FadeCurve::Logarithmic,
        ] {
            assert_eq!(c.gain(0.0), 0.0);
            assert_eq!(c.gain(1.0), 1.0);
        }
        assert!(FadeCurve::Exponential.gain(0.5) < FadeCurve::Linear.gain(0.5));
        assert!(FadeCurve::Logarithmic.gain(0.5) > FadeCurve::Linear.gain(0.5));
    }

    #[test]
    fn volume_and_width() {
        let s = sine(100.0, 0.1, SR);
        let mut slot = plain(s.clone());
        slot.settings.volume_db = -6.0206;
        let (l, _) = render(&slot, 0.1);
        assert!((l[600] - s.left[600] * 0.5).abs() < 1e-4);

        let stereo: SampleRef = Sample::new("st", SR, vec![1.0; 100], vec![0.0; 100]).into();
        let mut slot = plain(stereo);
        slot.settings.width = 0.0;
        let (l, r) = render(&slot, 0.01);
        assert_eq!(l, r);
    }

    #[test]
    fn empty_slot_adds_nothing() {
        let (l, r) = render(&SampleSlot::default(), 0.1);
        assert!(l.iter().chain(&r).all(|&v| v == 0.0));
    }

    #[test]
    fn alignment_finds_the_shift() {
        let s = sine(80.0, 0.2, SR);
        let reference = &s.left[..];
        let shifted: Vec<f32> = std::iter::repeat_n(0.0, 96)
            .chain(s.left.iter().copied())
            .collect();
        let shift = best_alignment(reference, &shifted, SR, 0.005);
        assert!((shift * SR + 96.0).abs() <= 1.0, "{}", shift * SR);
    }
}
