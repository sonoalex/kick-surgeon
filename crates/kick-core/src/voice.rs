//! Playback of a rendered kick on the audio thread.
//!
//! The kick comes in two parts ([`Parts`]): the fixed part plays as rendered, the keyed
//! part at the key-follow rate. The output is their sum.
//!
//! - Rate 1.0 plays the buffers sample for sample (bit-exact with the render).
//! - Other rates resample the keyed part with 4-point cubic Hermite interpolation.
//! - A new hit while one is sounding: the next few milliseconds of the old hit are copied
//!   into a small tail buffer and faded out, so the old kick buffer can be swapped for a
//!   newly rendered one at the same moment without a click.
//!
//! Nothing here allocates after [`KickVoice::new`] / [`KickVoice::set_sample_rate`].

use crate::{Kick, Parts};

/// Crossfade length when a hit interrupts a sounding one.
pub const DECLICK_SECONDS: f32 = 0.0015;

#[derive(Debug, Clone)]
pub struct KickVoice {
    active: bool,
    /// Play position in the fixed part (always rate 1).
    pos_fixed: usize,
    /// Play position in the keyed part.
    pos_keyed: f64,
    rate: f64,
    gain: f32,
    /// The interrupted hit's next stereo samples, faded out over their length.
    tail: Vec<(f32, f32)>,
    tail_len: usize,
    tail_pos: usize,
}

impl KickVoice {
    pub fn new(sample_rate: f32) -> Self {
        let mut voice = Self {
            active: false,
            pos_fixed: 0,
            pos_keyed: 0.0,
            rate: 1.0,
            gain: 1.0,
            tail: Vec::new(),
            tail_len: 0,
            tail_pos: 0,
        };
        voice.set_sample_rate(sample_rate);
        voice
    }

    /// Allocates the declick tail. Call outside the audio thread.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let n = ((DECLICK_SECONDS * sample_rate).ceil() as usize).max(1);
        self.tail = vec![(0.0, 0.0); n];
        self.reset();
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.tail_len = 0;
        self.tail_pos = 0;
    }

    pub fn is_active(&self) -> bool {
        self.active || self.tail_pos < self.tail_len
    }

    /// Starts a hit. `current` is the kick the voice has been playing until now (used to
    /// capture the declick tail); from the next [`next_sample`](Self::next_sample) on, pass
    /// the kick for the new hit, which may be a different one. `rate` applies to the keyed
    /// part.
    pub fn trigger(&mut self, current: Parts, rate: f32, gain: f32) {
        self.capture_tail(current);
        self.start(rate, gain);
    }

    /// First half of [`trigger`](Self::trigger): copies the sounding hit's next samples from
    /// `current` into the declick tail. After this the caller may swap the kick buffer.
    pub fn capture_tail(&mut self, current: Parts) {
        let mut captured = 0;
        if self.active {
            for i in 0..self.tail.len() {
                let s = self.read(current);
                self.tail[i] = s;
                captured = i + 1;
                if !self.active {
                    break;
                }
            }
        }
        // Any tail still fading from an earlier retrigger is dropped; at most 1.5 ms of it.
        self.tail_len = captured;
        self.tail_pos = 0;
        self.active = false;
    }

    /// Second half of [`trigger`](Self::trigger): starts the new hit from the beginning.
    pub fn start(&mut self, rate: f32, gain: f32) {
        self.active = true;
        self.pos_fixed = 0;
        self.pos_keyed = 0.0;
        self.rate = rate.clamp(0.125, 8.0) as f64;
        self.gain = gain;
    }

    /// Next stereo output sample. `kick` is the kick of the current hit.
    #[inline]
    pub fn next_sample(&mut self, kick: Parts) -> (f32, f32) {
        let (mut l, mut r) = if self.active {
            self.read(kick)
        } else {
            (0.0, 0.0)
        };
        if self.tail_pos < self.tail_len {
            let fade = 1.0 - self.tail_pos as f32 / self.tail_len as f32;
            let (tl, tr) = self.tail[self.tail_pos];
            l += tl * fade;
            r += tr * fade;
            self.tail_pos += 1;
        }
        (l, r)
    }

    /// Reads both parts at their play positions and advances them.
    #[inline]
    fn read(&mut self, kick: Parts) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        let fixed_on = self.pos_fixed < kick.fixed.len();
        if fixed_on {
            l = kick.fixed.left[self.pos_fixed];
            r = kick.fixed.right[self.pos_fixed];
            self.pos_fixed += 1;
        }
        let keyed_on = (self.pos_keyed as usize) < kick.keyed.len();
        if keyed_on {
            let (kl, kr) = read_at(kick.keyed, self.pos_keyed);
            l += kl;
            r += kr;
            self.pos_keyed += self.rate;
        }
        if !fixed_on && !keyed_on {
            self.active = false;
            return (0.0, 0.0);
        }
        (l * self.gain, r * self.gain)
    }
}

/// Stereo sample at a fractional position: exact on whole positions, Hermite otherwise.
#[inline]
fn read_at(kick: Kick, pos: f64) -> (f32, f32) {
    let i = pos as usize;
    let frac = (pos - i as f64) as f32;
    if frac == 0.0 {
        return (kick.left[i], kick.right[i]);
    }
    let interp = |x: &[f32]| {
        let at = |j: isize| -> f32 {
            if j < 0 {
                0.0
            } else {
                x.get(j as usize).copied().unwrap_or(0.0)
            }
        };
        let i = i as isize;
        hermite(at(i - 1), at(i), at(i + 1), at(i + 2), frac)
    };
    (interp(kick.left), interp(kick.right))
}

/// 4-point, 3rd-order Hermite interpolation between `y1` and `y2`.
#[inline]
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

/// Playback rate that tunes a kick with fundamental `root_hz` to a MIDI note.
pub fn key_follow_rate(note: u8, root_hz: f32) -> f32 {
    let note_hz = 440.0 * 2f32.powf((note as f32 - 69.0) / 12.0);
    note_hz / root_hz.max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render_kick, render_kick_parts, KickPatch, StereoKick};

    const SR: f32 = 48_000.0;

    /// The whole kick in the keyed part (follows the rate).
    fn keyed(kick: Kick) -> Parts {
        Parts {
            fixed: Kick::EMPTY,
            keyed: kick,
        }
    }

    fn play(voice: &mut KickVoice, kick: Parts, n: usize) -> Vec<f32> {
        (0..n).map(|_| voice.next_sample(kick).0).collect()
    }

    fn mono(x: &[f32]) -> StereoKick {
        StereoKick {
            left: x.to_vec(),
            right: x.to_vec(),
        }
    }

    #[test]
    fn rate_one_is_bit_exact() {
        let kick = render_kick(&KickPatch::default(), SR);
        let mut voice = KickVoice::new(SR);
        voice.trigger(keyed(kick.as_kick()), 1.0, 1.0);
        let out: Vec<(f32, f32)> = (0..kick.len() + 10)
            .map(|_| voice.next_sample(keyed(kick.as_kick())))
            .collect();
        let (l, r): (Vec<f32>, Vec<f32>) = out.into_iter().unzip();
        assert_eq!(&l[..kick.len()], &kick.left[..]);
        assert_eq!(&r[..kick.len()], &kick.right[..]);
        let out = l;
        assert!(out[kick.len()..].iter().all(|&s| s == 0.0));
        assert!(!voice.is_active());
    }

    #[test]
    fn octave_up_halves_length() {
        let kick = render_kick(&KickPatch::default(), SR);
        let mut voice = KickVoice::new(SR);
        voice.trigger(keyed(kick.as_kick()), 2.0, 1.0);
        let mut n = 0;
        while voice.is_active() {
            voice.next_sample(keyed(kick.as_kick()));
            n += 1;
        }
        // ceil(len / 2) samples, plus the call that finds the end of the buffer.
        assert!((n as isize - kick.len() as isize / 2).abs() <= 2, "{n}");
    }

    #[test]
    fn interpolation_is_smooth() {
        // A slow ramp resampled at an odd rate stays on the ramp.
        let ramp = mono(&(0..1000).map(|i| i as f32 / 1000.0).collect::<Vec<_>>());
        let mut voice = KickVoice::new(SR);
        voice.trigger(keyed(ramp.as_kick()), 0.37, 1.0);
        let out = play(&mut voice, keyed(ramp.as_kick()), 2000);
        for (k, &s) in out.iter().enumerate().skip(4) {
            let expected = (k as f32 * 0.37) / 1000.0;
            if expected < 0.99 {
                assert!((s - expected).abs() < 1e-4, "{k}: {s} vs {expected}");
            }
        }
    }

    #[test]
    fn retrigger_onto_a_new_buffer_does_not_click() {
        let old = render_kick(&KickPatch::default(), SR);
        let mut p = KickPatch::default();
        p.body.start_hz = 900.0;
        p.body.end_hz = 60.0;
        let new = render_kick(&p, SR);

        let mut voice = KickVoice::new(SR);
        voice.trigger(keyed(old.as_kick()), 1.0, 1.0);
        let mut out = play(&mut voice, keyed(old.as_kick()), 3001);
        voice.trigger(keyed(old.as_kick()), 1.0, 1.0); // capture the tail from the old buffer...
        out.extend(play(&mut voice, keyed(new.as_kick()), 3000)); // ...then play the new one

        let max_step = |x: &[f32]| {
            x.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0f32, f32::max)
        };
        // The switch must not jump further than the kicks themselves do.
        let own = max_step(&old.left).max(max_step(&new.left));
        let joined = max_step(&out);
        assert!(joined <= own + 0.02, "joined {joined}, own {own}");
    }

    #[test]
    fn empty_buffer_is_silent() {
        let mut voice = KickVoice::new(SR);
        voice.trigger(Parts::EMPTY, 1.0, 1.0);
        assert_eq!(voice.next_sample(Parts::EMPTY), (0.0, 0.0));
        assert!(!voice.is_active());
    }

    #[test]
    fn fixed_part_ignores_the_rate_and_the_sum_is_exact() {
        use crate::sample::Sample;
        let mut p = KickPatch::default();
        let x: Vec<f32> = (0..9000).map(|i| (i as f32 * 0.01).sin() * 0.3).collect();
        p.slots[0].sample = Some(Sample::new("s", SR, x.clone(), x).into());
        p.slots[0].settings.key_follow = true;
        let parts = render_kick_parts(&p, SR);
        let kick = render_kick(&p, SR);

        // Rate 1: the voice plays exactly the exported kick.
        let mut voice = KickVoice::new(SR);
        voice.trigger(parts.as_parts(), 1.0, 1.0);
        let out = play(&mut voice, parts.as_parts(), kick.len());
        assert_eq!(out, kick.left);

        // Rate 2: the fixed part (the synth) is unchanged, only the keyed sample moves.
        voice.trigger(parts.as_parts(), 2.0, 1.0);
        let fast = play(&mut voice, parts.as_parts(), kick.len());
        let fixed_only: Vec<f32> = fast
            .iter()
            .zip(&parts.fixed.left)
            .map(|(a, b)| a - b)
            .collect();
        // What is left is the keyed sample at double speed: it ends at half its length.
        assert!(fixed_only[4600..].iter().all(|v| v.abs() < 1e-6));
        assert!(fixed_only[..4400].iter().any(|v| v.abs() > 0.1));
    }

    #[test]
    fn key_follow_tunes_root_to_note() {
        // F1 is MIDI 29 (43.65 Hz): a kick rooted on F1 plays at rate 1 on F1, 2 on F2.
        assert!((key_follow_rate(29, 43.654) - 1.0).abs() < 1e-3);
        assert!((key_follow_rate(41, 43.654) - 2.0).abs() < 1e-3);
    }
}
