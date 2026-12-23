//! Kick clone: sets the synth (body + click) to sound like a reference one-shot.
//!
//! 1. The reference is cut to its hit (from the onset, at most [`MAX_SECONDS`]), summed to
//!    mono and normalised to a peak of 1.
//! 2. A first guess comes from analysis: the pitch track (zero crossings of the low end) gives
//!    the start and end pitch and the sweep, the level envelope gives the decay.
//! 3. A search then renders the synth and compares it with the reference, moving one
//!    parameter at a time and keeping what gets closer, with ever smaller steps. Closeness is
//!    the difference of their spectra over time (a fine view of the attack, a coarse one of
//!    the whole kick), pitch curves and level envelopes ([`Fit::distance`]).
//!
//! The clone is the synth alone (body, click, rumble; To Kick neutral), no samples. Not used on
//! the audio thread.

use crate::analysis::{fft_with, twiddles};
use crate::fx::Biquad;
use crate::{
    BodyParams, ClickParams, ClickSource, KickPatch, Layer, LayerMix, RumbleParams, Sample, ToKick,
    Wave, LOW_CUT_OFF_HZ,
};

/// Longest part of the reference that is compared.
pub const MAX_SECONDS: f32 = 1.2;
/// Search budget (renders) by default: about two seconds in a release build.
pub const DEFAULT_EVALS: usize = 900;

/// The synth settings that sound closest to the reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Cloned {
    pub body: BodyParams,
    pub click: ClickParams,
    /// Linear gain of the click layer (the body is at 1.0).
    pub click_level: f32,
    pub rumble: RumbleParams,
    /// Linear gain of the rumble layer; `None` when the reference needs none.
    pub rumble_level: Option<f32>,
    /// How close the synth gets, 0.0 to 1.0 (1.0: same spectra, pitch and envelope).
    pub score: f32,
    /// Where the hit starts in the reference file, in seconds.
    pub onset_s: f32,
    /// How long the reference's attack lasts after the onset, in seconds: where its
    /// high-frequency part has died down (for layering the real attack as a sample).
    pub attack_s: f32,
}

impl Cloned {
    /// Puts the clone in a patch: body, click and rumble set (rumble off if not needed), To Kick
    /// neutral. Samples are left alone.
    pub fn apply_to(&self, patch: &mut KickPatch) {
        patch.body = self.body;
        patch.click = self.click;
        patch.mix.body = Layer {
            level: 1.0,
            on: true,
            ..patch.mix.body
        };
        patch.mix.click = Layer {
            level: self.click_level,
            on: true,
            ..patch.mix.click
        };
        patch.rumble = self.rumble;
        match self.rumble_level {
            Some(level) => {
                patch.mix.rumble = Layer {
                    level,
                    on: true,
                    ..patch.mix.rumble
                }
            }
            None => patch.mix.rumble.on = false,
        }
        patch.to_kick = ToKick {
            per_layer: patch.to_kick.per_layer,
            mute: patch.to_kick.mute,
            solo: patch.to_kick.solo,
            ..neutral_to_kick()
        };
    }
}

/// Clones a reference kick with the default search budget.
pub fn clone_kick(sample: &Sample) -> Result<Cloned, String> {
    clone_kick_with(sample, DEFAULT_EVALS)
}

/// Clones a reference kick, rendering the synth at most `max_evals` times.
pub fn clone_kick_with(sample: &Sample, max_evals: usize) -> Result<Cloned, String> {
    let reference = Reference::new(sample)?;
    let fit = Fit::new(&reference);
    let mut search = Search::new(&fit, guess(&reference), max_evals);
    search.run();
    // The triangle body: worth a try from the sine's answer.
    let sine = search.best.clone();
    let mut tri = sine.clone();
    tri.wave = Wave::Triangle;
    let tri_loss = fit.distance(&tri);
    if tri_loss < search.best_loss {
        search.best = tri;
        search.best_loss = tri_loss;
        search.evals = 0;
        search.max_evals = max_evals / 3;
        search.run();
    }
    let best = &search.best;
    Ok(Cloned {
        body: best.body(),
        click: best.click(),
        click_level: best.click_level(),
        rumble: best.rumble(),
        rumble_level: best.rumble_level(),
        score: score(search.best_loss),
        onset_s: reference.onset_s,
        attack_s: reference.attack_s,
    })
}

/// Distance to a 0..1 closeness for display. A distance of 0 is 1.0; about 2 (a few dB off
/// on average) reads as 70 %, and 12 or more as 0.
fn score(distance: f32) -> f32 {
    (1.0 - distance / 12.0).clamp(0.0, 1.0).powf(2.0)
}

// ------------------------------------------------------------------------- the reference

struct Reference {
    sample_rate: f32,
    /// Mono, from the onset, peak 1.0.
    x: Vec<f32>,
    onset_s: f32,
    attack_s: f32,
}

impl Reference {
    fn new(sample: &Sample) -> Result<Self, String> {
        let sr = sample.sample_rate;
        if sample.is_empty() || sr < 8000.0 {
            return Err("The reference is empty".into());
        }
        let mono: Vec<f32> = sample
            .left
            .iter()
            .zip(&sample.right)
            .map(|(l, r)| 0.5 * (l + r))
            .collect();
        let peak = mono.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if peak < 1e-4 {
            return Err("The reference is silent".into());
        }
        // Onset: the first sample above -34 dB of the peak, less 0.3 ms.
        let first = mono.iter().position(|v| v.abs() > 0.02 * peak).unwrap_or(0);
        let onset = first.saturating_sub((0.0003 * sr) as usize);
        let max = (MAX_SECONDS * sr) as usize;
        let mut x: Vec<f32> = mono[onset..].iter().take(max).map(|v| v / peak).collect();
        // End where the level stays under -60 dB.
        let env = envelope_db(&x, sr);
        let frame = env_frame(sr);
        let last = env.iter().rposition(|&d| d > -60.0).unwrap_or(0);
        x.truncate(((last + 1) * frame).clamp((0.1 * sr) as usize, x.len().max(1)));
        if x.len() < (0.03 * sr) as usize {
            return Err("The reference is too short to be a kick".into());
        }
        let attack_s = attack_seconds(&x, sr);
        Ok(Self {
            sample_rate: sr,
            x,
            onset_s: onset as f32 / sr,
            attack_s,
        })
    }

    fn seconds(&self) -> f32 {
        self.x.len() as f32 / self.sample_rate
    }
}

/// Where the high end (above 2 kHz) has fallen 30 dB below its peak, in seconds: the attack.
/// Between 5 and 60 ms.
fn attack_seconds(x: &[f32], sr: f32) -> f32 {
    let mut hp = Biquad::highpass(2000.0, 0.707, sr);
    let high: Vec<f32> = x.iter().map(|&v| hp.tick(v)).collect();
    let env = envelope_db(&high, sr);
    let peak_i = env
        .iter()
        .enumerate()
        .fold((0, f32::MIN), |b, (i, &d)| if d > b.1 { (i, d) } else { b })
        .0;
    let peak = env.get(peak_i).copied().unwrap_or(-100.0);
    let end = env[peak_i..]
        .iter()
        .position(|&d| d < peak - 30.0)
        .map(|i| i + peak_i)
        .unwrap_or(env.len());
    ((end * env_frame(sr)) as f32 / sr).clamp(0.005, 0.06)
}

// ------------------------------------------------------------------------- features

/// Envelope frames: 2 ms.
fn env_frame(sr: f32) -> usize {
    ((0.002 * sr) as usize).max(1)
}

/// RMS level in 2 ms frames, in dB (floor -100).
fn envelope_db(x: &[f32], sr: f32) -> Vec<f32> {
    x.chunks(env_frame(sr))
        .map(|c| {
            let ms = c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32;
            10.0 * ms.max(1e-10).log10()
        })
        .collect()
}

/// Rising zero crossings of the low end (below ~1 kHz) as (time, frequency) points: one per
/// cycle, from the period between neighbouring crossings.
fn pitch_track(x: &[f32], sr: f32) -> Vec<(f32, f32)> {
    let mut lp1 = Biquad::lowpass(1000.0, 0.707, sr);
    let mut lp2 = Biquad::lowpass(1000.0, 0.707, sr);
    let low: Vec<f32> = x.iter().map(|&v| lp2.tick(lp1.tick(v))).collect();
    let peak = low.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let gate = peak * 0.01; // -40 dB: ignore crossings in the noise floor
    let mut crossings: Vec<f32> = Vec::new();
    let mut last_big = 0usize;
    for i in 1..low.len() {
        if low[i].abs() > gate {
            last_big = i;
        }
        if low[i - 1] <= 0.0 && low[i] > 0.0 && i - last_big < (0.03 * sr) as usize {
            let frac = -low[i - 1] / (low[i] - low[i - 1]);
            crossings.push((i - 1) as f32 + frac);
        }
    }
    crossings
        .windows(2)
        .filter_map(|w| {
            let period = (w[1] - w[0]) / sr;
            let hz = 1.0 / period;
            (15.0..=2500.0)
                .contains(&hz)
                .then_some((0.5 * (w[0] + w[1]) / sr, hz))
        })
        .collect()
}

/// The pitch track on a fixed time grid (every 2 ms up to 300 ms), in semitones; NaN where
/// there is no cycle nearby.
fn pitch_grid(track: &[(f32, f32)], seconds: f32) -> Vec<f32> {
    let n = (seconds.min(0.3) / 0.002) as usize;
    (0..n)
        .map(|k| {
            let t = k as f32 * 0.002;
            let after = track.iter().position(|p| p.0 >= t);
            let hz = match after {
                Some(0) => {
                    let p = track[0];
                    (p.0 - t < 1.5 / p.1).then_some(p.1)
                }
                Some(j) => {
                    let (a, b) = (track[j - 1], track[j]);
                    // A gap of more than two periods: no pitch here.
                    (b.0 - a.0 < 2.5 / a.1.min(b.1))
                        .then(|| a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0).max(1e-6))
                }
                None => track
                    .last()
                    .and_then(|p| (t - p.0 < 1.5 / p.1).then_some(p.1)),
            };
            hz.map(|h| 12.0 * (h / 440.0).log2()).unwrap_or(f32::NAN)
        })
        .collect()
}

/// Log-spaced band energies of short-time spectra, in dB.
struct Spectrogram {
    size: usize,
    hop: usize,
    frames: usize,
    /// Per band: the FFT bins it sums (at least one).
    bands: Vec<(usize, usize)>,
    window: Vec<f32>,
    twiddles: Vec<(f32, f32)>,
}

impl Spectrogram {
    fn new(sr: f32, size: usize, hop: usize, seconds: f32, f_lo: f32, f_hi: f32, n: usize) -> Self {
        let samples = (seconds * sr) as usize;
        let frames = samples.saturating_sub(size) / hop + 1;
        let hz_per_bin = sr / size as f32;
        let f_hi = f_hi.min(0.45 * sr);
        let bands = (0..n)
            .map(|b| {
                let lo = f_lo * (f_hi / f_lo).powf(b as f32 / n as f32);
                let hi = f_lo * (f_hi / f_lo).powf((b + 1) as f32 / n as f32);
                let a = (lo / hz_per_bin).round() as usize;
                let z = ((hi / hz_per_bin).round() as usize).max(a + 1);
                (a.min(size / 2), z.min(size / 2 + 1))
            })
            .collect();
        let window = (0..size)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos())
            .collect();
        Self {
            size,
            hop,
            frames,
            bands,
            window,
            twiddles: twiddles(size),
        }
    }

    /// Band powers, frame by frame (not yet in dB).
    fn powers(&self, x: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.frames * self.bands.len());
        let mut re = vec![0.0; self.size];
        let mut im = vec![0.0; self.size];
        for f in 0..self.frames {
            let start = f * self.hop;
            for i in 0..self.size {
                re[i] = x.get(start + i).copied().unwrap_or(0.0) * self.window[i];
                im[i] = 0.0;
            }
            fft_with(&mut re, &mut im, &self.twiddles);
            for &(a, z) in &self.bands {
                let p: f32 = (a..z).map(|k| re[k] * re[k] + im[k] * im[k]).sum();
                out.push(p / (z - a) as f32);
            }
        }
        out
    }
}

/// Everything compared, for one signal.
struct Features {
    coarse: Vec<f32>,
    fine: Vec<f32>,
    env: Vec<f32>,
    pitch: Vec<f32>,
}

/// The reference's features and how to compare a synth setting with them.
struct Fit {
    sample_rate: f32,
    len: usize,
    coarse: Spectrogram,
    fine: Spectrogram,
    /// Power floors (-70 dB under the reference's loudest band) per spectrogram.
    floors: (f32, f32),
    reference: Features,
}

impl Fit {
    fn new(r: &Reference) -> Self {
        let sr = r.sample_rate;
        let secs = r.seconds();
        let size = |s: f32| ((s * sr) as usize).next_power_of_two();
        // Coarse: ~85 ms frames over the whole kick, 25 Hz to 16 kHz in third-octave-ish bands.
        let coarse = Spectrogram::new(sr, size(0.085), size(0.085) / 2, secs, 25.0, 16_000.0, 36);
        // Fine: ~6 ms frames over the first 80 ms (the attack and the sweep), 150 Hz up.
        let fine = Spectrogram::new(
            sr,
            size(0.006),
            size(0.006) / 4,
            secs.min(0.08),
            150.0,
            16_000.0,
            20,
        );
        let pc = coarse.powers(&r.x);
        let pf = fine.powers(&r.x);
        let floor = |p: &[f32]| p.iter().fold(0.0f32, |m, &v| m.max(v)) * 1e-7 + 1e-20;
        let floors = (floor(&pc), floor(&pf));
        let to_db = |p: Vec<f32>, fl: f32| p.into_iter().map(|v| 10.0 * (v + fl).log10()).collect();
        let reference = Features {
            coarse: to_db(pc, floors.0),
            fine: to_db(pf, floors.1),
            env: envelope_db(&r.x, sr),
            pitch: pitch_grid(&pitch_track(&r.x, sr), secs),
        };
        Self {
            sample_rate: sr,
            len: r.x.len(),
            coarse,
            fine,
            floors,
            reference,
        }
    }

    fn features(&self, x: &[f32]) -> Features {
        let to_db = |p: Vec<f32>, fl: f32| p.into_iter().map(|v| 10.0 * (v + fl).log10()).collect();
        let secs = self.len as f32 / self.sample_rate;
        Features {
            coarse: to_db(self.coarse.powers(x), self.floors.0),
            fine: to_db(self.fine.powers(x), self.floors.1),
            env: envelope_db(x, self.sample_rate),
            pitch: pitch_grid(&pitch_track(x, self.sample_rate), secs),
        }
    }

    /// How far a synth setting is from the reference: a weighted sum of mean differences
    /// (dB for spectra and envelope, semitones for pitch). 0 is identical.
    fn distance(&self, p: &Point) -> f32 {
        let x = p.render(self.sample_rate, self.len);
        let f = self.features(&x);
        let r = &self.reference;
        let mean_abs = |a: &[f32], b: &[f32], floor: f32| {
            let n = a.len().min(b.len()).max(1);
            a.iter()
                .zip(b)
                .map(|(x, y)| (x.max(floor) - y.max(floor)).abs())
                .sum::<f32>()
                / n as f32
        };
        let peak_db = |v: &[f32]| v.iter().fold(f32::MIN, |m, &x| m.max(x));
        let coarse_floor = peak_db(&r.coarse) - 60.0;
        let fine_floor = peak_db(&r.fine) - 60.0;
        let env_floor = peak_db(&r.env) - 60.0;
        let coarse = mean_abs(&f.coarse, &r.coarse, coarse_floor);
        let fine = mean_abs(&f.fine, &r.fine, fine_floor);
        let env = mean_abs(&f.env, &r.env, env_floor);
        let mut pitch = 0.0;
        let mut counted = 0;
        for (a, b) in f.pitch.iter().zip(&r.pitch) {
            match (a.is_nan(), b.is_nan()) {
                (false, false) => pitch += (a - b).abs().min(12.0),
                (true, true) => continue,
                _ => pitch += 4.0,
            }
            counted += 1;
        }
        let pitch = if counted > 0 {
            pitch / counted as f32
        } else {
            0.0
        };
        0.35 * coarse + 0.2 * fine + 0.25 * env + 0.6 * pitch
    }
}

// ------------------------------------------------------------------------- the search space

/// Search dimensions, each mapped from 0..1.
const DIMS: usize = 14;

#[derive(Debug, Clone, PartialEq)]
struct Point {
    u: [f32; DIMS],
    wave: Wave,
}

fn log_map(u: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(u.clamp(0.0, 1.0))
}

fn log_unmap(v: f32, lo: f32, hi: f32) -> f32 {
    ((v.max(lo).min(hi) / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0)
}

fn lin_map(u: f32, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * u.clamp(0.0, 1.0)
}

fn lin_unmap(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
}

// Ranges, matching the plugin's parameters.
const START: (f32, f32) = (40.0, 2000.0);
const END: (f32, f32) = (20.0, 200.0);
const SWEEP: (f32, f32) = (0.001, 0.3);
const DECAY: (f32, f32) = (0.02, 2.0);
const CLICK_DB: (f32, f32) = (-40.0, 6.0);
const TONE: (f32, f32) = (500.0, 12_000.0);
const CLICK_DECAY: (f32, f32) = (0.001, 0.1);
const CLICK_HP: (f32, f32) = (20.0, 5000.0);
const OFFSET: (f32, f32) = (-0.004, 0.004);
const RUMBLE_DB: (f32, f32) = (-40.0, 6.0);
const RUMBLE_DECAY: (f32, f32) = (0.2, 6.0);
const RUMBLE_LP: (f32, f32) = (40.0, 1000.0);
/// At or below this level the rumble counts as off.
const RUMBLE_OFF_DB: f32 = -38.0;

impl Point {
    fn body(&self) -> BodyParams {
        let u = &self.u;
        BodyParams {
            wave: self.wave,
            start_hz: log_map(u[0], START.0, START.1),
            end_hz: log_map(u[1], END.0, END.1),
            sweep_s: log_map(u[2], SWEEP.0, SWEEP.1),
            curve: u[3].clamp(0.0, 1.0),
            decay_s: log_map(u[4], DECAY.0, DECAY.1),
            drive: u[5].clamp(0.0, 1.0),
        }
    }

    fn click(&self) -> ClickParams {
        let u = &self.u;
        ClickParams {
            source: ClickSource::Noise,
            tone_hz: log_map(u[7], TONE.0, TONE.1),
            decay_s: log_map(u[8], CLICK_DECAY.0, CLICK_DECAY.1),
            offset_s: lin_map(u[10], OFFSET.0, OFFSET.1),
            hp_hz: log_map(u[9], CLICK_HP.0, CLICK_HP.1),
            width: 0.0,
        }
    }

    fn click_level(&self) -> f32 {
        crate::db_to_gain(lin_map(self.u[6], CLICK_DB.0, CLICK_DB.1))
    }

    /// The rumble layer's gain, or `None` when it is off.
    fn rumble_level(&self) -> Option<f32> {
        let db = lin_map(self.u[11], RUMBLE_DB.0, RUMBLE_DB.1);
        (db > RUMBLE_OFF_DB).then(|| crate::db_to_gain(db))
    }

    fn rumble(&self) -> RumbleParams {
        RumbleParams {
            decay_s: log_map(self.u[12], RUMBLE_DECAY.0, RUMBLE_DECAY.1),
            lowpass_hz: log_map(self.u[13], RUMBLE_LP.0, RUMBLE_LP.1),
            ..RumbleParams::default()
        }
    }

    fn patch(&self) -> KickPatch {
        KickPatch {
            body: self.body(),
            click: self.click(),
            rumble: self.rumble(),
            mix: LayerMix {
                click: Layer::at(self.click_level()),
                body: Layer::at(1.0),
                rumble: match self.rumble_level() {
                    Some(g) => Layer::at(g),
                    None => Layer {
                        on: false,
                        ..Layer::at(0.0)
                    },
                },
            },
            to_kick: neutral_to_kick(),
            ..KickPatch::default()
        }
    }

    /// The synth, mono, peak 1, cut or padded to `len` samples.
    fn render(&self, sample_rate: f32, len: usize) -> Vec<f32> {
        let k = crate::render::render_synth_head(&self.patch(), sample_rate, len);
        let mut x: Vec<f32> = k.mid();
        let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if peak > 1e-9 {
            for v in &mut x {
                *v /= peak;
            }
        }
        x
    }
}

/// To Kick set so it changes nothing: what the clone is fitted (and applied) with.
pub fn neutral_to_kick() -> ToKick {
    ToKick {
        on: true,
        level: 1.0,
        tilt_db: 0.0,
        low_cut_hz: LOW_CUT_OFF_HZ,
        width: 0.0,
        ..ToKick::default()
    }
}

/// The first guess, from analysis of the reference.
fn guess(r: &Reference) -> Point {
    let sr = r.sample_rate;
    let track = pitch_track(&r.x, sr);
    let env = envelope_db(&r.x, sr);
    let frame_s = env_frame(sr) as f32 / sr;
    let peak_i = env
        .iter()
        .enumerate()
        .fold((0, f32::MIN), |b, (i, &d)| if d > b.1 { (i, d) } else { b })
        .0;
    let peak = env[peak_i];
    // Where the level is down 30 dB: the settled body is before that.
    let quiet_t = env[peak_i..]
        .iter()
        .position(|&d| d < peak - 30.0)
        .map(|i| (i + peak_i) as f32 * frame_s)
        .unwrap_or(r.seconds());

    let median = |mut v: Vec<f32>| -> Option<f32> {
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        Some(v[v.len() / 2])
    };
    let settled: Vec<f32> = track
        .iter()
        .filter(|p| p.0 > 0.06 && p.0 < quiet_t.max(0.08))
        .map(|p| p.1)
        .collect();
    let end = median(settled)
        .or_else(|| median(track.iter().rev().take(5).map(|p| p.1).collect()))
        .unwrap_or(50.0)
        .clamp(END.0, END.1);
    let start = median(track.iter().take(3).map(|p| p.1).collect())
        .unwrap_or(end * 6.0)
        .max(end * 1.5)
        .clamp(START.0, START.1);
    let target = end + (start - end) * (-1.0f32).exp();
    let sweep = track
        .iter()
        .find(|p| p.1 < target)
        .map(|p| p.0)
        .unwrap_or(0.03)
        .clamp(SWEEP.0, SWEEP.1);

    // Decay: a straight line through the level (dB) from 5 ms after the peak down to -40 dB.
    let from = peak_i + (0.005 / frame_s) as usize;
    let to = env[peak_i..]
        .iter()
        .position(|&d| d < peak - 40.0)
        .map(|i| i + peak_i)
        .unwrap_or(env.len());
    let decay = if to > from + 3 {
        let pts: Vec<(f32, f32)> = (from..to).map(|i| (i as f32 * frame_s, env[i])).collect();
        let n = pts.len() as f32;
        let (mt, md) = pts
            .iter()
            .fold((0.0, 0.0), |(a, b), p| (a + p.0 / n, b + p.1 / n));
        let (num, den) = pts.iter().fold((0.0, 0.0), |(a, b), p| {
            (a + (p.0 - mt) * (p.1 - md), b + (p.0 - mt) * (p.0 - mt))
        });
        let slope = num / den.max(1e-9); // dB per second, negative
        if slope < -1.0 {
            // Power in dB falls 8.69 dB per amplitude time constant.
            8.686 / -slope
        } else {
            0.4
        }
    } else {
        0.25
    }
    .clamp(DECAY.0, DECAY.1);

    // Click: how much high end the attack has.
    let mut hp = Biquad::highpass(2000.0, 0.707, sr);
    let n = ((0.02 * sr) as usize).min(r.x.len());
    let (mut high, mut all) = (0.0f32, 0.0f32);
    for &v in &r.x[..n] {
        let h = hp.tick(v);
        high += h * h;
        all += v * v;
    }
    let ratio = high / all.max(1e-12);
    let click_db = (10.0 * ratio.max(1e-4).log10() + 6.0).clamp(CLICK_DB.0, CLICK_DB.1);

    let mut u = [0.5; DIMS];
    u[0] = log_unmap(start, START.0, START.1);
    u[1] = log_unmap(end, END.0, END.1);
    u[2] = log_unmap(sweep, SWEEP.0, SWEEP.1);
    u[3] = 0.5;
    u[4] = log_unmap(decay, DECAY.0, DECAY.1);
    u[5] = 0.2;
    u[6] = lin_unmap(click_db, CLICK_DB.0, CLICK_DB.1);
    u[7] = log_unmap(4000.0, TONE.0, TONE.1);
    u[8] = log_unmap(r.attack_s / 3.0, CLICK_DECAY.0, CLICK_DECAY.1);
    u[9] = log_unmap(1000.0, CLICK_HP.0, CLICK_HP.1);
    u[10] = lin_unmap(0.0, OFFSET.0, OFFSET.1);
    // Rumble: start just above off; the search turns it up if the tail asks for it.
    u[11] = lin_unmap(RUMBLE_OFF_DB + 4.0, RUMBLE_DB.0, RUMBLE_DB.1);
    u[12] = log_unmap(1.5, RUMBLE_DECAY.0, RUMBLE_DECAY.1);
    u[13] = log_unmap(250.0, RUMBLE_LP.0, RUMBLE_LP.1);
    Point {
        u,
        wave: Wave::Sine,
    }
}

/// Pattern search with restarts. Each round tries each dimension (and pairs that trade off
/// against each other) a step up and down, keeps what helps, and halves a step when neither
/// direction does. When the steps are tiny it restarts from a nudged copy of the best point
/// (basin hopping), until the budget is spent.
struct Search<'a> {
    fit: &'a Fit,
    best: Point,
    best_loss: f32,
    evals: usize,
    max_evals: usize,
    rng: u32,
}

/// Dimensions that trade off against each other: moved together as well.
const PAIRS: [(usize, usize); 7] = [(0, 2), (2, 3), (0, 3), (6, 9), (6, 8), (11, 12), (4, 11)];
const MIN_STEP: f32 = 0.004;

impl<'a> Search<'a> {
    fn new(fit: &'a Fit, start: Point, max_evals: usize) -> Self {
        let best_loss = fit.distance(&start);
        Self {
            fit,
            best: start,
            best_loss,
            evals: 1,
            max_evals,
            rng: 0x9E37_79B9,
        }
    }

    /// Deterministic noise in -1..1.
    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    fn try_point(&mut self, p: Point, current: &mut (Point, f32)) -> bool {
        let loss = self.fit.distance(&p);
        self.evals += 1;
        if loss < current.1 {
            *current = (p, loss);
            true
        } else {
            false
        }
    }

    /// One local descent from `start`, with fresh steps.
    fn descend(&mut self, start: (Point, f32), first_step: f32) -> (Point, f32) {
        // Order: what matters most first (pitch, decay), the click last.
        const ORDER: [usize; DIMS] = [1, 4, 0, 2, 3, 5, 11, 12, 13, 6, 8, 7, 9, 10];
        let mut cur = start;
        let mut step = [first_step; DIMS];
        while self.evals < self.max_evals && step.iter().any(|&s| s > MIN_STEP) {
            for &d in &ORDER {
                if step[d] <= MIN_STEP || self.evals >= self.max_evals {
                    continue;
                }
                let mut moved = false;
                for dir in [1.0f32, -1.0] {
                    let mut p = cur.0.clone();
                    p.u[d] = (p.u[d] + dir * step[d]).clamp(0.0, 1.0);
                    if p.u[d] != cur.0.u[d] && self.try_point(p, &mut cur) {
                        moved = true;
                        break;
                    }
                }
                step[d] = (step[d] * if moved { 1.3 } else { 0.5 }).min(0.25);
            }
            for &(a, b) in &PAIRS {
                if self.evals >= self.max_evals || (step[a] <= MIN_STEP && step[b] <= MIN_STEP) {
                    continue;
                }
                for (da, db) in [(1.0f32, 1.0f32), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                    let mut p = cur.0.clone();
                    p.u[a] = (p.u[a] + da * step[a].max(MIN_STEP)).clamp(0.0, 1.0);
                    p.u[b] = (p.u[b] + db * step[b].max(MIN_STEP)).clamp(0.0, 1.0);
                    if self.evals >= self.max_evals || self.try_point(p, &mut cur) {
                        break;
                    }
                }
            }
        }
        cur
    }

    fn run(&mut self) {
        let mut first = true;
        while self.evals < self.max_evals {
            let start = if first {
                (self.best.clone(), self.best_loss)
            } else {
                // Restart near the best point.
                let mut p = self.best.clone();
                for v in p.u.iter_mut() {
                    *v = (*v + 0.08 * self.noise()).clamp(0.0, 1.0);
                }
                let loss = self.fit.distance(&p);
                self.evals += 1;
                (p, loss)
            };
            let (p, loss) = self.descend(start, if first { 0.12 } else { 0.06 });
            if loss < self.best_loss {
                self.best = p;
                self.best_loss = loss;
            }
            first = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_kick;

    const SR: f32 = 44_100.0;

    fn reference(patch: &KickPatch) -> Sample {
        let k = render_kick(patch, SR);
        // Some silence before the hit, as in a real file.
        let pad = vec![0.0; 300];
        let left = [pad.clone(), k.left].concat();
        let right = [pad, k.right].concat();
        Sample::new("ref", SR, left, right)
    }

    fn target() -> KickPatch {
        let mut p = KickPatch {
            body: BodyParams {
                wave: Wave::Sine,
                start_hz: 320.0,
                end_hz: 52.0,
                sweep_s: 0.035,
                curve: 0.55,
                decay_s: 0.3,
                drive: 0.25,
            },
            ..KickPatch::default()
        };
        p.mix.click = Layer::at(crate::db_to_gain(-14.0));
        p.mix.rumble.on = false;
        p.to_kick = neutral_to_kick();
        p
    }

    #[test]
    fn first_guess_reads_pitch_and_decay() {
        let r = Reference::new(&reference(&target())).unwrap();
        let g = guess(&r).body();
        assert!((g.end_hz / 52.0 - 1.0).abs() < 0.05, "end {}", g.end_hz);
        assert!(g.start_hz > 150.0, "start {}", g.start_hz);
        assert!((0.15..0.6).contains(&g.decay_s), "decay {}", g.decay_s);
        assert!(
            (r.onset_s - 300.0 / SR).abs() < 0.001,
            "onset {}",
            r.onset_s
        );
    }

    #[test]
    fn the_clone_gets_close_to_a_synth_kick() {
        let sample = reference(&target());
        let fit = Fit::new(&Reference::new(&sample).unwrap());
        let first = fit.distance(&guess(&Reference::new(&sample).unwrap()));
        // Small budget: tests run unoptimised.
        let c = clone_kick_with(&sample, 120).unwrap();
        let t = target().body;
        assert!(
            (c.body.end_hz / t.end_hz - 1.0).abs() < 0.04,
            "end {}",
            c.body.end_hz
        );
        assert!(
            (c.body.decay_s / t.decay_s - 1.0).abs() < 0.3,
            "decay {}",
            c.body.decay_s
        );
        assert!(c.score > 0.6, "score {} (first guess {first})", c.score);
    }

    #[test]
    fn identical_is_a_perfect_score_and_silence_is_refused() {
        assert_eq!(score(0.0), 1.0);
        assert!(score(2.0) > 0.6 && score(2.0) < 0.8);
        assert_eq!(score(20.0), 0.0);
        let silent = Sample::new("s", SR, vec![0.0; 4410], vec![0.0; 4410]);
        assert!(clone_kick(&silent).is_err());
    }

    #[test]
    fn pitch_grid_reads_a_sine() {
        let x: Vec<f32> = (0..(0.3 * SR) as usize)
            .map(|i| (std::f32::consts::TAU * 55.0 * i as f32 / SR).sin())
            .collect();
        let g = pitch_grid(&pitch_track(&x, SR), 0.3);
        let a1 = 12.0 * (55.0f32 / 440.0).log2();
        let valid: Vec<f32> = g.iter().copied().filter(|v| !v.is_nan()).collect();
        assert!(valid.len() > 100);
        // The low-pass settles in the first cycle (same for reference and synth): skip 25 ms.
        let bad: Vec<(usize, f32)> = g
            .iter()
            .copied()
            .enumerate()
            .skip(13)
            .filter(|(_, v)| !v.is_nan() && (v - a1).abs() >= 0.05)
            .collect();
        assert!(bad.is_empty(), "{a1} {bad:?}");
    }
}
