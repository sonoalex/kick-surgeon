//! FX tab: an effect chain on the summed kick.
//!
//! Seven modules, in any order: Drive, EQ, Transient, Filter, Glue (compressor), Clipper and
//! Limiter.
//! The chain runs per sample on the audio thread, after the voice. At each hit the plugin
//! snapshots the settings, [`FxChain::configure`]s the chain and [`FxChain::reset`]s it, so a
//! hit played from silence is processed exactly like [`apply_fx`] processes the export.
//!
//! Drive and Clipper run at 1-8x oversampling (linear-phase half-band FIR stages), so
//! saturation does not alias back into the audible band. That adds a small latency (at most
//! about 1 ms each), and the Limiter's look-ahead adds its own (up to 3 ms); the same in
//! playback and export.
//!
//! Nothing in [`FxChain`] allocates after [`FxChain::new`]: all state is fixed-size.

use crate::dsp::{db_to_gain, fast_tanh, gain_to_db, OnePole};
use crate::StereoKick;
use std::f32::consts::{PI, TAU};

// ---------------------------------------------------------------- settings

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    Drive,
    Eq,
    Transient,
    Filter,
    Glue,
    Clipper,
    Limiter,
}

impl Module {
    pub const ALL: [Module; 7] = [
        Module::Drive,
        Module::Eq,
        Module::Transient,
        Module::Filter,
        Module::Glue,
        Module::Clipper,
        Module::Limiter,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Module::Drive => "Drive",
            Module::Eq => "EQ",
            Module::Transient => "Transient",
            Module::Filter => "Filter",
            Module::Glue => "Glue",
            Module::Clipper => "Clipper",
            Module::Limiter => "Limiter",
        }
    }

    pub fn index(self) -> usize {
        Module::ALL.iter().position(|&m| m == self).unwrap_or(0)
    }
}

/// Number of places in the chain.
pub const CHAIN_LEN: usize = 7;
/// Filter low cut at or below this is off.
pub const FX_LOW_CUT_OFF_HZ: f32 = 10.0;
/// Filter high cut at or above this is off.
pub const FX_HIGH_CUT_OFF_HZ: f32 = 20_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriveFx {
    pub on: bool,
    /// 0..1.
    pub drive: f32,
    /// Low-pass after the saturation, in Hz.
    pub tone_hz: f32,
    /// Dry/wet, 0..1.
    pub mix: f32,
    pub out_db: f32,
    /// 1, 2, 4 or 8.
    pub oversample: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqFx {
    pub on: bool,
    /// Low shelf at 80 Hz.
    pub low_db: f32,
    /// Bell at `mid_hz`.
    pub mid_db: f32,
    pub mid_hz: f32,
    /// High shelf at 8 kHz.
    pub high_db: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransientFx {
    pub on: bool,
    /// Gain on the attack, dB.
    pub attack_db: f32,
    /// Gain on the sustain, dB.
    pub sustain_db: f32,
    /// How long the detector counts as "attack", seconds.
    pub speed_s: f32,
    pub mix: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterFx {
    pub on: bool,
    pub low_cut_hz: f32,
    /// 24 dB/oct instead of 12.
    pub steep: bool,
    pub high_cut_hz: f32,
    /// Resonance (Q of the first stage), 0.5..4.
    pub res: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlueFx {
    pub on: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_s: f32,
    pub release_s: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipFx {
    pub on: bool,
    pub ceiling_db: f32,
    /// Softness, 0 (hard) to 1.
    pub knee: f32,
    /// 1, 2, 4 or 8.
    pub oversample: u8,
    /// Gain into the clipper.
    pub gain_db: f32,
}

/// Look-ahead peak limiter: the output never passes the ceiling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimitFx {
    pub on: bool,
    /// Gain into the limiter.
    pub gain_db: f32,
    pub ceiling_db: f32,
    /// How far ahead it sees peaks coming (and its latency), seconds, 0..[`LIMIT_MAX_LOOKAHEAD_S`].
    pub lookahead_s: f32,
    pub release_s: f32,
}

/// Longest Limiter look-ahead, seconds.
pub const LIMIT_MAX_LOOKAHEAD_S: f32 = 0.003;

/// Everything the FX tab sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxSettings {
    /// The whole chain ("After"); off is "Before".
    pub on: bool,
    /// Modules in processing order; `None` is an empty place.
    pub order: [Option<Module>; CHAIN_LEN],
    pub drive: DriveFx,
    pub eq: EqFx,
    pub transient: TransientFx,
    pub filter: FilterFx,
    pub glue: GlueFx,
    pub clip: ClipFx,
    pub limit: LimitFx,
}

impl Default for FxSettings {
    /// The mockup's settings, with every module bypassed: a neutral starting point.
    fn default() -> Self {
        Self {
            on: true,
            order: Module::ALL.map(Some),
            drive: DriveFx {
                on: false,
                drive: 0.35,
                tone_hz: 2400.0,
                mix: 1.0,
                out_db: -2.0,
                oversample: 2,
            },
            eq: EqFx {
                on: false,
                low_db: 2.0,
                mid_db: -3.0,
                mid_hz: 350.0,
                high_db: 1.0,
            },
            transient: TransientFx {
                on: false,
                attack_db: 4.0,
                sustain_db: -2.0,
                speed_s: 0.008,
                mix: 0.8,
            },
            filter: FilterFx {
                on: false,
                low_cut_hz: 30.0,
                steep: true,
                high_cut_hz: 16_000.0,
                res: 0.707,
            },
            glue: GlueFx {
                on: false,
                threshold_db: -18.0,
                ratio: 4.0,
                attack_s: 0.010,
                release_s: 0.080,
            },
            clip: ClipFx {
                on: false,
                ceiling_db: -0.3,
                knee: 0.4,
                oversample: 4,
                gain_db: 3.0,
            },
            limit: LimitFx {
                on: false,
                gain_db: 3.0,
                ceiling_db: -0.3,
                lookahead_s: 0.001,
                release_s: 0.05,
            },
        }
    }
}

impl FxSettings {
    pub fn module_on(&self, m: Module) -> bool {
        match m {
            Module::Drive => self.drive.on,
            Module::Eq => self.eq.on,
            Module::Transient => self.transient.on,
            Module::Filter => self.filter.on,
            Module::Glue => self.glue.on,
            Module::Clipper => self.clip.on,
            Module::Limiter => self.limit.on,
        }
    }

    pub fn set_module_on(&mut self, m: Module, on: bool) {
        match m {
            Module::Drive => self.drive.on = on,
            Module::Eq => self.eq.on = on,
            Module::Transient => self.transient.on = on,
            Module::Filter => self.filter.on = on,
            Module::Glue => self.glue.on = on,
            Module::Clipper => self.clip.on = on,
            Module::Limiter => self.limit.on = on,
        }
    }

    /// Does the chain change the sound at all?
    pub fn active(&self) -> bool {
        self.on && self.order.iter().flatten().any(|&m| self.module_on(m))
    }

    /// How late the chain's output is, in samples (rounded): the oversampled Drive and
    /// Clipper, and the Limiter's look-ahead. The same in playback and [`apply_fx`].
    pub fn latency_samples(&self, sample_rate: f32) -> usize {
        if !self.active() {
            return 0;
        }
        let mut latency = 0.0f32;
        for &m in self.order.iter().flatten() {
            if !self.module_on(m) {
                continue;
            }
            latency += match m {
                // The dry part of the mix is not delayed; the wet part sets the timing.
                Module::Drive if self.drive.mix > 0.0 => {
                    Oversampler::latency(self.drive.oversample)
                }
                Module::Clipper => Oversampler::latency(self.clip.oversample),
                Module::Limiter => (self.limit.window(sample_rate) - 1) as f32,
                _ => 0.0,
            };
        }
        latency.round() as usize
    }

    /// The most [`latency_samples`](Self::latency_samples) can be at `sample_rate`: Drive and
    /// Clipper at 8x and the Limiter's longest look-ahead. The plugin reports this to the host
    /// and pads the output up to it, so the reported latency never changes.
    pub fn max_latency_samples(sample_rate: f32) -> usize {
        let mut s = FxSettings {
            on: true,
            ..Default::default()
        };
        for m in [Module::Drive, Module::Clipper, Module::Limiter] {
            s.set_module_on(m, true);
            if !s.order.contains(&Some(m)) {
                if let Some(free) = s.order.iter_mut().find(|p| p.is_none()) {
                    *free = Some(m);
                }
            }
        }
        s.drive.mix = 1.0;
        s.drive.oversample = 8;
        s.clip.oversample = 8;
        s.limit.lookahead_s = LIMIT_MAX_LOOKAHEAD_S;
        s.latency_samples(sample_rate)
    }
}

// ---------------------------------------------------------------- building blocks

/// Second-order IIR section (RBJ cookbook), transposed direct form II.
#[derive(Debug, Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub const IDENTITY: Biquad = Biquad {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
        z1: 0.0,
        z2: 0.0,
    };

    fn from(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn w(f: f32, sr: f32) -> (f32, f32) {
        let w0 = TAU * f.clamp(5.0, 0.49 * sr) / sr;
        (w0.cos(), w0.sin())
    }

    pub fn lowpass(f: f32, q: f32, sr: f32) -> Self {
        let (c, s) = Self::w(f, sr);
        let alpha = s / (2.0 * q);
        Self::from(
            [(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    pub fn highpass(f: f32, q: f32, sr: f32) -> Self {
        let (c, s) = Self::w(f, sr);
        let alpha = s / (2.0 * q);
        Self::from(
            [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    pub fn peak(f: f32, q: f32, db: f32, sr: f32) -> Self {
        let (c, s) = Self::w(f, sr);
        let a = 10f32.powf(db / 40.0);
        let alpha = s / (2.0 * q);
        Self::from(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        )
    }

    fn shelf(f: f32, db: f32, sr: f32, high: bool) -> Self {
        let (c, s) = Self::w(f, sr);
        let a = 10f32.powf(db / 40.0);
        // Shelf slope S = 1.
        let alpha = s / 2.0 * 2f32.sqrt();
        let k = 2.0 * a.sqrt() * alpha;
        if high {
            Self::from(
                [
                    a * ((a + 1.0) + (a - 1.0) * c + k),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                    a * ((a + 1.0) + (a - 1.0) * c - k),
                ],
                [
                    (a + 1.0) - (a - 1.0) * c + k,
                    2.0 * ((a - 1.0) - (a + 1.0) * c),
                    (a + 1.0) - (a - 1.0) * c - k,
                ],
            )
        } else {
            Self::from(
                [
                    a * ((a + 1.0) - (a - 1.0) * c + k),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                    a * ((a + 1.0) - (a - 1.0) * c - k),
                ],
                [
                    (a + 1.0) + (a - 1.0) * c + k,
                    -2.0 * ((a - 1.0) + (a + 1.0) * c),
                    (a + 1.0) + (a - 1.0) * c - k,
                ],
            )
        }
    }

    pub fn low_shelf(f: f32, db: f32, sr: f32) -> Self {
        Self::shelf(f, db, sr, false)
    }

    pub fn high_shelf(f: f32, db: f32, sr: f32) -> Self {
        Self::shelf(f, db, sr, true)
    }

    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// Magnitude response at `f`, in dB.
    pub fn response_db(&self, f: f32, sr: f32) -> f32 {
        let w = TAU * f / sr;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let num_re = self.b0 + self.b1 * c1 + self.b2 * c2;
        let num_im = -(self.b1 * s1 + self.b2 * s2);
        let den_re = 1.0 + self.a1 * c1 + self.a2 * c2;
        let den_im = -(self.a1 * s1 + self.a2 * s2);
        let num = num_re * num_re + num_im * num_im;
        let den = (den_re * den_re + den_im * den_im).max(1e-20);
        10.0 * (num / den).max(1e-20).log10()
    }
}

/// Taps of the half-band FIR used for each 2x oversampling stage.
const HB_TAPS: usize = 63;

/// Number of even taps (the odd ones are zero, but for the centre).
const HB_EVEN: usize = HB_TAPS / 2 + 1;
const _: () = assert!(HB_EVEN.is_multiple_of(8));
/// The centre tap of a half-band filter with unity DC gain.
const HB_CENTRE: f32 = 0.5;

/// The even taps of [`halfband`].
fn halfband_even() -> [f32; HB_EVEN] {
    let h = halfband();
    std::array::from_fn(|k| h[2 * k])
}

/// Linear-phase half-band low-pass (windowed sinc, Blackman-Harris), cutoff at a quarter of
/// the oversampled rate, unity DC gain.
fn halfband() -> [f32; HB_TAPS] {
    let mut h = [0.0f32; HB_TAPS];
    let m = (HB_TAPS - 1) as f32;
    let mut sum = 0.0;
    for (n, tap) in h.iter_mut().enumerate() {
        let x = n as f32 - m / 2.0;
        let sinc = if x == 0.0 {
            0.5
        } else {
            (PI * 0.5 * x).sin() / (PI * x)
        };
        let t = TAU * n as f32 / m;
        let window =
            0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos() - 0.01168 * (3.0 * t).cos();
        *tap = sinc * window;
        sum += *tap;
    }
    for tap in h.iter_mut() {
        *tap /= sum;
    }
    h
}

/// A delay line read as a contiguous slice (written twice, so no wrap-around on read).
#[derive(Debug, Clone, Copy)]
struct History {
    buf: [f32; 2 * HB_TAPS],
    pos: usize,
}

impl History {
    const fn new() -> Self {
        Self {
            buf: [0.0; 2 * HB_TAPS],
            pos: 0,
        }
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.pos = if self.pos == 0 {
            HB_TAPS - 1
        } else {
            self.pos - 1
        };
        self.buf[self.pos] = x;
        self.buf[self.pos + HB_TAPS] = x;
    }

    /// The last `HB_TAPS` samples, newest first.
    #[inline]
    fn recent(&self) -> &[f32] {
        &self.buf[self.pos..self.pos + HB_TAPS]
    }
}

/// Dot product of the even taps with the first `HB_EVEN` samples, in eight lanes (so the
/// compiler can vectorise it).
#[inline]
fn dot(taps: &[f32; HB_EVEN], x: &[f32]) -> f32 {
    let mut acc = [0.0f32; 8];
    let (taps, x) = (taps.as_chunks::<8>().0, x[..HB_EVEN].as_chunks::<8>().0);
    for (t, x) in taps.iter().zip(x) {
        for i in 0..8 {
            acc[i] += t[i] * x[i];
        }
    }
    acc.iter().sum()
}

/// One 2x stage: up-sampler and down-sampler.
#[derive(Debug, Clone, Copy)]
struct Stage {
    up: History,
    /// The down-sampler's input, split by phase: every second sample...
    down_even: History,
    /// ...and the ones in between (only the centre tap reads these).
    down_odd: History,
}

impl Stage {
    const fn new() -> Self {
        Self {
            up: History::new(),
            down_even: History::new(),
            down_odd: History::new(),
        }
    }

    /// Zero-stuff and filter: one input sample gives two output samples.
    ///
    /// Half-band: every odd tap is zero except the centre one, so the two output phases are
    /// the even taps over the inputs, and the centre tap times one input.
    #[inline]
    fn up(&mut self, even: &[f32; HB_EVEN], x: f32) -> (f32, f32) {
        self.up.push(x);
        let r = self.up.recent();
        let a = dot(even, r);
        let b = HB_CENTRE * r[HB_TAPS / 4];
        // Gain 2 makes up for the inserted zeros.
        (2.0 * a, 2.0 * b)
    }

    /// Filter and decimate: two input samples give one output sample.
    #[inline]
    fn down(&mut self, even: &[f32; HB_EVEN], x0: f32, x1: f32) -> f32 {
        // Newest first, the stream reads x1, x0, x1', x0', ...: the even taps see the x1s,
        // the centre tap (odd) one x0.
        self.down_even.push(x1);
        self.down_odd.push(x0);
        dot(even, self.down_even.recent()) + HB_CENTRE * self.down_odd.recent()[HB_TAPS / 4]
    }
}

/// Up to 8x oversampling for one channel.
#[derive(Debug, Clone, Copy)]
pub struct Oversampler {
    h: [f32; HB_EVEN],
    stages: [Stage; 3],
}

impl Default for Oversampler {
    fn default() -> Self {
        Self {
            h: halfband_even(),
            stages: [Stage::new(); 3],
        }
    }
}

impl Oversampler {
    /// Group delay at `factor`, in input samples. The filters are linear-phase, so it is the
    /// same at every frequency. Each 2x stage adds two filters of `(HB_TAPS - 1) / 2` samples
    /// at its own rate, less one sample there because the down-sampler keeps the second
    /// sample of each pair.
    pub fn latency(factor: u8) -> f32 {
        let stages = match factor {
            0 | 1 => 0,
            2 => 1,
            4 => 2,
            _ => 3,
        };
        (HB_TAPS - 2) as f32 * (1.0 - 0.5f32.powi(stages))
    }

    pub fn reset(&mut self) {
        self.stages = [Stage::new(); 3];
    }

    /// Runs `f` at `factor` (1, 2, 4 or 8) times the sample rate on one input sample.
    #[inline]
    pub fn process(&mut self, x: f32, factor: u8, f: &mut impl FnMut(f32) -> f32) -> f32 {
        let n_stages = match factor {
            0 | 1 => return f(x),
            2 => 1,
            4 => 2,
            _ => 3,
        };
        let mut buf = [0.0f32; 8];
        buf[0] = x;
        let mut m = 1;
        for s in 0..n_stages {
            let mut out = [0.0f32; 8];
            for i in 0..m {
                let (a, b) = self.stages[s].up(&self.h, buf[i]);
                out[2 * i] = a;
                out[2 * i + 1] = b;
            }
            buf = out;
            m *= 2;
        }
        for v in buf.iter_mut().take(m) {
            *v = f(*v);
        }
        for s in (0..n_stages).rev() {
            for i in 0..m / 2 {
                buf[i] = self.stages[s].down(&self.h, buf[2 * i], buf[2 * i + 1]);
            }
            m /= 2;
        }
        buf[0]
    }
}

/// One-pole smoothing coefficient for a time constant in seconds.
fn coef(seconds: f32, sr: f32) -> f32 {
    (-1.0 / (seconds.max(1e-5) * sr)).exp()
}

/// Peak follower with separate attack and release.
#[derive(Debug, Clone, Copy, Default)]
struct Follower {
    att: f32,
    rel: f32,
    env: f32,
}

impl Follower {
    fn set(&mut self, attack_s: f32, release_s: f32, sr: f32) {
        self.att = coef(attack_s, sr);
        self.rel = coef(release_s, sr);
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let c = if x > self.env { self.att } else { self.rel };
        self.env = x + c * (self.env - x);
        self.env
    }
}

// ---------------------------------------------------------------- module curves (for the UI)

impl DriveFx {
    /// The saturation's transfer curve (before mix and output gain).
    pub fn transfer(&self, x: f32) -> f32 {
        DriveShape::new(self).apply(x)
    }
}

/// The Drive module's saturation (as [`crate::dsp::drive`]) with its constants worked out.
#[derive(Debug, Clone, Copy)]
struct DriveShape {
    gain: f32,
    norm: f32,
}

impl Default for DriveShape {
    fn default() -> Self {
        Self {
            gain: 1.0,
            norm: 1.0,
        }
    }
}

impl DriveShape {
    fn new(d: &DriveFx) -> Self {
        let amount = d.drive.clamp(0.0, 1.0);
        let gain = 1.0 + amount * 9.0;
        Self {
            gain,
            norm: 1.0 / gain.tanh(),
        }
    }

    #[inline]
    fn apply(&self, x: f32) -> f32 {
        fast_tanh(x * self.gain) * self.norm
    }
}

impl EqFx {
    fn sections(&self, sr: f32) -> [Biquad; 3] {
        [
            Biquad::low_shelf(80.0, self.low_db, sr),
            Biquad::peak(self.mid_hz, 1.0, self.mid_db, sr),
            Biquad::high_shelf(8000.0, self.high_db, sr),
        ]
    }

    pub fn response_db(&self, f: f32, sr: f32) -> f32 {
        self.sections(sr).iter().map(|b| b.response_db(f, sr)).sum()
    }
}

impl FilterFx {
    /// Active sections, `IDENTITY` where a stage is off.
    fn sections(&self, sr: f32) -> [Biquad; 4] {
        let mut s = [Biquad::IDENTITY; 4];
        let res = self.res.clamp(0.5, 4.0);
        // Butterworth 4th order: Q 0.541 and 1.307; the resonance scales the first.
        let (q1, q2) = (0.5412 * res / std::f32::consts::FRAC_1_SQRT_2, 1.3066);
        if self.low_cut_hz > FX_LOW_CUT_OFF_HZ {
            if self.steep {
                s[0] = Biquad::highpass(self.low_cut_hz, q1, sr);
                s[1] = Biquad::highpass(self.low_cut_hz, q2, sr);
            } else {
                s[0] = Biquad::highpass(self.low_cut_hz, res, sr);
            }
        }
        if self.high_cut_hz < FX_HIGH_CUT_OFF_HZ {
            if self.steep {
                s[2] = Biquad::lowpass(self.high_cut_hz, q1, sr);
                s[3] = Biquad::lowpass(self.high_cut_hz, q2, sr);
            } else {
                s[2] = Biquad::lowpass(self.high_cut_hz, res, sr);
            }
        }
        s
    }

    pub fn response_db(&self, f: f32, sr: f32) -> f32 {
        self.sections(sr).iter().map(|b| b.response_db(f, sr)).sum()
    }
}

/// Release of the Transient envelope detectors, seconds.
const TRANSIENT_RELEASE_S: f32 = 0.04;

/// Knee width of the Glue compressor, dB.
const GLUE_KNEE_DB: f32 = 6.0;

impl GlueFx {
    /// Static curve: output level for an input level, dB.
    pub fn static_out_db(&self, in_db: f32) -> f32 {
        in_db - self.reduction_db(in_db)
    }

    /// Gain reduction (positive dB) for an input level.
    fn reduction_db(&self, in_db: f32) -> f32 {
        let over = in_db - self.threshold_db;
        let slope = 1.0 - 1.0 / self.ratio.max(1.0);
        let w = GLUE_KNEE_DB;
        if over <= -w / 2.0 {
            0.0
        } else if over >= w / 2.0 {
            over * slope
        } else {
            let x = over + w / 2.0;
            slope * x * x / (2.0 * w)
        }
    }
}

impl ClipFx {
    /// The clipping curve (after the input gain).
    pub fn curve(&self, x: f32) -> f32 {
        ClipShape::new(self).apply(x)
    }
}

/// The clipper's curve with its constants worked out.
#[derive(Debug, Clone, Copy, Default)]
struct ClipShape {
    /// Ceiling (linear).
    ceiling: f32,
    /// Where the knee starts.
    linear_to: f32,
    /// Knee width (0 for a hard clip).
    knee: f32,
}

impl ClipShape {
    fn new(clip: &ClipFx) -> Self {
        let ceiling = db_to_gain(clip.ceiling_db);
        let k = clip.knee.clamp(0.0, 1.0);
        Self {
            ceiling,
            linear_to: ceiling * (1.0 - k),
            knee: ceiling * k,
        }
    }

    #[inline]
    fn apply(&self, x: f32) -> f32 {
        let a = x.abs();
        if a <= self.linear_to {
            x
        } else if self.knee > 0.0 {
            x.signum() * (self.linear_to + self.knee * fast_tanh((a - self.linear_to) / self.knee))
        } else {
            x.signum() * self.ceiling
        }
    }
}

impl LimitFx {
    /// Static curve: output level for an input level, dB.
    pub fn static_out_db(&self, in_db: f32) -> f32 {
        (in_db + self.gain_db).min(self.ceiling_db)
    }

    /// Look-ahead in samples (the window and the latency is one less).
    fn window(&self, sr: f32) -> usize {
        ((self.lookahead_s.clamp(0.0, LIMIT_MAX_LOOKAHEAD_S) * sr).round() as usize + 1)
            .min(LIMIT_RING)
    }
}

/// Ring size of the Limiter's buffers: the longest look-ahead at 192 kHz fits.
const LIMIT_RING: usize = 1024;
const _: () = assert!(LIMIT_RING.is_power_of_two());
const _: () = assert!(((LIMIT_MAX_LOOKAHEAD_S * 192_000.0) as usize) < LIMIT_RING);

/// The Limiter's state (stereo-linked).
///
/// Per sample: the gain each input needs (`ceiling / peak`), the minimum of that over the
/// look-ahead window, an instant-attack/smooth-release follower, then a moving average over
/// the same window. Every gain the average takes in was already at or below the gain needed
/// by the sample leaving the delay line, so the average is too: no overshoot, and the gain
/// ramps down over the window instead of jumping.
#[derive(Debug, Clone)]
struct Limiter {
    window: usize,
    gain: f32,
    ceiling: f32,
    release: f32,
    /// Samples processed since the reset.
    n: u64,
    delay: [[f32; LIMIT_RING]; 2],
    /// Sliding minimum: a monotonic queue of (sample index, gain), as a ring.
    q_idx: [u64; LIMIT_RING],
    q_val: [f32; LIMIT_RING],
    q_head: usize,
    q_len: usize,
    /// Follower output, and its last `window` values for the moving average.
    held: f32,
    smooth: [f32; LIMIT_RING],
    sum: f64,
}

impl Limiter {
    fn new() -> Self {
        Self {
            window: 1,
            gain: 1.0,
            ceiling: 1.0,
            release: 0.0,
            n: 0,
            delay: [[0.0; LIMIT_RING]; 2],
            q_idx: [0; LIMIT_RING],
            q_val: [0.0; LIMIT_RING],
            q_head: 0,
            q_len: 0,
            held: 1.0,
            smooth: [1.0; LIMIT_RING],
            sum: 1.0,
        }
    }

    fn configure(&mut self, l: &LimitFx, sr: f32) {
        self.gain = db_to_gain(l.gain_db);
        self.ceiling = db_to_gain(l.ceiling_db);
        self.release = coef(l.release_s, sr);
        let window = l.window(sr);
        if window != self.window {
            self.window = window;
            self.sum = self.recent_sum();
        }
    }

    /// Sum of the last `window` follower values (exact, to restart the running sum).
    fn recent_sum(&self) -> f64 {
        (0..self.window as u64)
            .map(|k| self.smooth[(self.n.wrapping_sub(1 + k)) as usize & (LIMIT_RING - 1)] as f64)
            .sum()
    }

    fn reset(&mut self) {
        self.n = 0;
        self.delay = [[0.0; LIMIT_RING]; 2];
        self.q_head = 0;
        self.q_len = 0;
        self.held = 1.0;
        self.smooth = [1.0; LIMIT_RING];
        self.sum = self.window as f64;
    }

    /// Limits one sample, with a hard clamp at the ceiling for rounding errors.
    #[inline]
    fn process(&mut self, x: &mut [f32; 2]) {
        let c = self.ceiling;
        *x = self.step(*x).map(|v| v.clamp(-c, c));
    }

    /// One sample through the delay line and gain, without the final clamp.
    #[inline]
    fn step(&mut self, x: [f32; 2]) -> [f32; 2] {
        const MASK: usize = LIMIT_RING - 1;
        let n = self.n;
        let w = self.window as u64;
        let i = n as usize & MASK;
        let (l, r) = (x[0] * self.gain, x[1] * self.gain);
        self.delay[0][i] = l;
        self.delay[1][i] = r;

        // Gain this sample needs.
        let peak = l.abs().max(r.abs());
        let need = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };

        // Sliding minimum over the window.
        while self.q_len > 0 {
            let back = (self.q_head + self.q_len - 1) & MASK;
            if self.q_val[back] >= need {
                self.q_len -= 1;
            } else {
                break;
            }
        }
        let back = (self.q_head + self.q_len) & MASK;
        self.q_idx[back] = n;
        self.q_val[back] = need;
        self.q_len += 1;
        while self.q_idx[self.q_head] + w <= n {
            self.q_head = (self.q_head + 1) & MASK;
            self.q_len -= 1;
        }
        let min = self.q_val[self.q_head];

        // Instant attack, smooth release.
        self.held = if min < self.held {
            min
        } else {
            min + self.release * (self.held - min)
        };

        // Moving average over the window.
        let old = self.smooth[(n.wrapping_sub(w)) as usize & MASK];
        self.smooth[i] = self.held;
        self.sum += self.held as f64 - old as f64;
        let g = (self.sum / w as f64) as f32;

        let out = (n.wrapping_sub(w - 1)) as usize & MASK;
        self.n = n + 1;
        [self.delay[0][out] * g, self.delay[1][out] * g]
    }
}

// ---------------------------------------------------------------- the chain

#[derive(Debug, Clone, Copy)]
struct Channel {
    drive_os: Oversampler,
    drive_tone: OnePole,
    eq: [Biquad; 3],
    filter: [Biquad; 4],
    clip_os: Oversampler,
}

impl Channel {
    fn new(sr: f32) -> Self {
        Self {
            drive_os: Oversampler::default(),
            drive_tone: OnePole::new(20_000.0, sr),
            eq: [Biquad::IDENTITY; 3],
            filter: [Biquad::IDENTITY; 4],
            clip_os: Oversampler::default(),
        }
    }
}

/// The FX chain's state for one stereo stream.
#[derive(Debug, Clone)]
pub struct FxChain {
    sr: f32,
    settings: FxSettings,
    active: bool,
    ch: [Channel; 2],
    // Transient detectors (stereo-linked).
    tr_fast: Follower,
    tr_slow: Follower,
    // Glue (stereo-linked).
    glue_det: Follower,
    glue_gr: f32,
    glue_att: f32,
    glue_rel: f32,
    drive_out: f32,
    clip_gain: f32,
    clip_shape: ClipShape,
    drive_shape: DriveShape,
    limiter: Limiter,
}

impl FxChain {
    pub fn new(sample_rate: f32) -> Self {
        let mut chain = Self {
            sr: sample_rate,
            settings: FxSettings::default(),
            active: false,
            ch: [Channel::new(sample_rate); 2],
            tr_fast: Follower::default(),
            tr_slow: Follower::default(),
            glue_det: Follower::default(),
            glue_gr: 0.0,
            glue_att: 0.0,
            glue_rel: 0.0,
            drive_out: 1.0,
            clip_gain: 1.0,
            clip_shape: ClipShape::default(),
            drive_shape: DriveShape::default(),
            limiter: Limiter::new(),
        };
        let s = chain.settings;
        chain.configure(&s);
        chain
    }

    pub fn settings(&self) -> &FxSettings {
        &self.settings
    }

    /// Applies new settings (coefficients only; the state is kept). No allocation.
    pub fn configure(&mut self, s: &FxSettings) {
        let sr = self.sr;
        self.settings = *s;
        self.active = s.active();
        for ch in self.ch.iter_mut() {
            ch.drive_tone = OnePole::new(s.drive.tone_hz, sr);
            let eq = s.eq.sections(sr);
            let filt = s.filter.sections(sr);
            for (dst, src) in ch.eq.iter_mut().zip(eq) {
                let state = (dst.z1, dst.z2);
                *dst = src;
                (dst.z1, dst.z2) = state;
            }
            for (dst, src) in ch.filter.iter_mut().zip(filt) {
                let state = (dst.z1, dst.z2);
                *dst = src;
                (dst.z1, dst.z2) = state;
            }
        }
        let t = &s.transient;
        let speed = t.speed_s.max(0.0005);
        // Release longer than a kick's lowest period, so the envelope does not ripple.
        self.tr_fast.set(0.0001, TRANSIENT_RELEASE_S, sr);
        self.tr_slow.set(speed, TRANSIENT_RELEASE_S, sr);
        self.glue_det.set(0.0002, 0.005, sr);
        self.glue_att = coef(s.glue.attack_s, sr);
        self.glue_rel = coef(s.glue.release_s, sr);
        self.drive_out = db_to_gain(s.drive.out_db);
        self.clip_gain = db_to_gain(s.clip.gain_db);
        self.clip_shape = ClipShape::new(&s.clip);
        self.drive_shape = DriveShape::new(&s.drive);
        self.limiter.configure(&s.limit, sr);
    }

    /// Clears all state (filters, detectors, oversamplers): as if nothing had played.
    pub fn reset(&mut self) {
        for ch in self.ch.iter_mut() {
            ch.drive_os.reset();
            ch.clip_os.reset();
            ch.drive_tone = OnePole::new(self.settings.drive.tone_hz, self.sr);
            for b in ch.eq.iter_mut().chain(ch.filter.iter_mut()) {
                b.reset();
            }
        }
        for f in [&mut self.tr_fast, &mut self.tr_slow, &mut self.glue_det] {
            f.env = 0.0;
        }
        self.glue_gr = 0.0;
        self.limiter.reset();
    }

    /// Processes one stereo sample.
    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if !self.active {
            return (l, r);
        }
        let mut x = [l, r];
        let order = self.settings.order;
        for m in order.iter().flatten() {
            if !self.settings.module_on(*m) {
                continue;
            }
            match m {
                Module::Drive => self.drive(&mut x),
                Module::Eq => {
                    for (c, v) in x.iter_mut().enumerate() {
                        for b in self.ch[c].eq.iter_mut() {
                            *v = b.tick(*v);
                        }
                    }
                }
                Module::Transient => self.transient(&mut x),
                Module::Filter => {
                    for (c, v) in x.iter_mut().enumerate() {
                        for b in self.ch[c].filter.iter_mut() {
                            *v = b.tick(*v);
                        }
                    }
                }
                Module::Glue => self.glue(&mut x),
                Module::Clipper => self.clip(&mut x),
                Module::Limiter => self.limiter.process(&mut x),
            }
        }
        (x[0], x[1])
    }

    fn drive(&mut self, x: &mut [f32; 2]) {
        let d = self.settings.drive;
        for (c, v) in x.iter_mut().enumerate() {
            let dry = *v;
            let ch = &mut self.ch[c];
            let shape = self.drive_shape;
            let mut sat = |s: f32| shape.apply(s);
            let wet = ch
                .drive_tone
                .tick(ch.drive_os.process(dry, d.oversample, &mut sat));
            *v = (dry + (wet - dry) * d.mix.clamp(0.0, 1.0)) * self.drive_out;
        }
    }

    fn transient(&mut self, x: &mut [f32; 2]) {
        let t = self.settings.transient;
        let level = x[0].abs().max(x[1].abs());
        let db = |v: f32| gain_to_db(v.max(1e-6));
        // Attack: how far the envelope runs ahead of a slower copy of itself. The rest of the
        // sounding kick is sustain (gated, so silence is left alone).
        let env = self.tr_fast.tick(level);
        let slow = self.tr_slow.tick(env);
        let attack = ((db(env) - db(slow)) / 6.0).clamp(0.0, 1.0);
        let present = ((db(env) + 60.0) / 12.0).clamp(0.0, 1.0);
        let sustain = (1.0 - attack) * present;
        let g = db_to_gain(t.attack_db * attack + t.sustain_db * sustain);
        let wet = 1.0 - t.mix.clamp(0.0, 1.0) + t.mix.clamp(0.0, 1.0) * g;
        x[0] *= wet;
        x[1] *= wet;
    }

    fn glue(&mut self, x: &mut [f32; 2]) {
        let g = self.settings.glue;
        let level = self.glue_det.tick(x[0].abs().max(x[1].abs()));
        let target = g.reduction_db(gain_to_db(level.max(1e-6)));
        let c = if target > self.glue_gr {
            self.glue_att
        } else {
            self.glue_rel
        };
        self.glue_gr = target + c * (self.glue_gr - target);
        let gain = db_to_gain(-self.glue_gr);
        x[0] *= gain;
        x[1] *= gain;
    }

    fn clip(&mut self, x: &mut [f32; 2]) {
        let shape = self.clip_shape;
        let factor = self.settings.clip.oversample;
        let gain = self.clip_gain;
        for (c, v) in x.iter_mut().enumerate() {
            let mut f = |s: f32| shape.apply(s);
            *v = self.ch[c].clip_os.process(*v * gain, factor, &mut f);
        }
    }
}

/// Runs the chain from a fresh state over a rendered kick, as the plugin does for a hit.
pub fn apply_fx(settings: &FxSettings, sample_rate: f32, kick: &mut StereoKick) {
    if !settings.active() {
        return;
    }
    let mut chain = FxChain::new(sample_rate);
    chain.configure(settings);
    chain.reset();
    for (l, r) in kick.left.iter_mut().zip(kick.right.iter_mut()) {
        (*l, *r) = chain.process(*l, *r);
    }
}

/// [`apply_fx`] with the chain's latency taken out: the output lines up with the input and
/// keeps its length. This is what an exported one-shot needs (its transient on sample 0).
pub fn apply_fx_aligned(settings: &FxSettings, sample_rate: f32, kick: &mut StereoKick) {
    let latency = settings.latency_samples(sample_rate);
    let len = kick.len();
    for ch in [&mut kick.left, &mut kick.right] {
        ch.resize(len + latency, 0.0);
    }
    apply_fx(settings, sample_rate, kick);
    for ch in [&mut kick.left, &mut kick.right] {
        ch.drain(..latency);
    }
}

/// Loudness of a one-shot, in LUFS: ITU-R BS.1770 K-weighting and mean square over the whole
/// kick (no gating, which suits a single short hit).
pub fn loudness_lufs(kick: &StereoKick, sample_rate: f32) -> f32 {
    if kick.is_empty() {
        return f32::NEG_INFINITY;
    }
    let mut total = 0.0f64;
    for ch in [&kick.left, &kick.right] {
        let mut shelf = Biquad::high_shelf(1681.97, 4.0, sample_rate);
        let mut hp = Biquad::highpass(38.13, 0.5003, sample_rate);
        let ms: f64 = ch
            .iter()
            .map(|&x| {
                let y = hp.tick(shelf.tick(x)) as f64;
                y * y
            })
            .sum::<f64>()
            / ch.len() as f64;
        total += ms;
    }
    (-0.691 + 10.0 * total.max(1e-20).log10()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(hz: f32, seconds: f32, amp: f32) -> StereoKick {
        let x: Vec<f32> = (0..(seconds * SR) as usize)
            .map(|i| (TAU * hz * i as f32 / SR).sin() * amp)
            .collect();
        StereoKick {
            left: x.clone(),
            right: x,
        }
    }

    fn kick() -> StereoKick {
        crate::render_kick(&crate::KickPatch::default(), SR)
    }

    fn only(m: Module) -> FxSettings {
        let mut s = FxSettings::default();
        s.set_module_on(m, true);
        s
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn bypassed_chain_is_bit_exact() {
        let k = kick();
        let mut out = k.clone();
        apply_fx(&FxSettings::default(), SR, &mut out);
        assert_eq!(out, k);
        let mut off = only(Module::Drive);
        off.on = false;
        apply_fx(&off, SR, &mut out);
        assert_eq!(out, k);
    }

    #[test]
    fn streaming_after_reset_matches_apply_fx() {
        let mut s = FxSettings::default();
        for m in Module::ALL {
            s.set_module_on(m, true);
        }
        let k = kick();
        let mut offline = k.clone();
        apply_fx(&s, SR, &mut offline);

        // A chain that has been running on something else, then configured and reset.
        let mut chain = FxChain::new(SR);
        chain.configure(&only(Module::Glue));
        for i in 0..5000 {
            chain.process((i as f32 * 0.1).sin(), 0.3);
        }
        chain.configure(&s);
        chain.reset();
        let (l, r): (Vec<f32>, Vec<f32>) = k
            .left
            .iter()
            .zip(&k.right)
            .map(|(&a, &b)| chain.process(a, b))
            .unzip();
        assert_eq!(l, offline.left);
        assert_eq!(r, offline.right);
        assert!(l.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn order_matters() {
        let mut a = FxSettings::default();
        a.drive.on = true;
        a.drive.drive = 1.0;
        a.eq.on = true;
        a.eq.low_db = 12.0;
        let mut b = a;
        b.order = [
            Some(Module::Eq),
            Some(Module::Drive),
            None,
            None,
            None,
            None,
            None,
        ];
        let (mut x, mut y) = (kick(), kick());
        apply_fx(&a, SR, &mut x);
        apply_fx(&b, SR, &mut y);
        assert_ne!(x, y);
    }

    #[test]
    fn removed_modules_do_nothing() {
        let mut s = only(Module::Drive);
        s.order = [None, Some(Module::Eq), None, None, None, None, None];
        assert!(!s.active());
    }

    #[test]
    fn eq_and_filter_responses() {
        let eq = EqFx {
            on: true,
            low_db: 6.0,
            mid_db: -6.0,
            mid_hz: 400.0,
            high_db: 3.0,
        };
        assert!((eq.response_db(20.0, SR) - 6.0).abs() < 0.5);
        assert!((eq.response_db(400.0, SR) + 6.0).abs() < 0.5);
        assert!((eq.response_db(19_000.0, SR) - 3.0).abs() < 0.5);

        let f = FilterFx {
            on: true,
            low_cut_hz: 60.0,
            steep: true,
            high_cut_hz: 5000.0,
            res: 0.707,
        };
        assert!((f.response_db(60.0, SR) + 3.0).abs() < 0.6);
        assert!(f.response_db(30.0, SR) < -20.0);
        assert!(f.response_db(1000.0, SR).abs() < 0.5);
        assert!(f.response_db(10_000.0, SR) < -20.0);

        // Processing matches the response: a 30 Hz sine through the filter drops ~24 dB.
        let mut s = only(Module::Filter);
        s.filter = f;
        let mut x = sine(30.0, 1.0, 0.5);
        apply_fx(&s, SR, &mut x);
        let db = gain_to_db(rms(&x.left[24_000..]) / (0.5 / 2f32.sqrt()));
        assert!((db - f.response_db(30.0, SR)).abs() < 0.5, "{db}");
    }

    #[test]
    fn clipper_respects_its_ceiling() {
        for os in [1, 2, 4, 8] {
            let mut s = only(Module::Clipper);
            s.clip.oversample = os;
            s.clip.ceiling_db = -6.0;
            s.clip.knee = 0.0;
            s.clip.gain_db = 12.0;
            let mut x = sine(100.0, 0.3, 0.9);
            apply_fx(&s, SR, &mut x);
            let p = peak(&x.left);
            let ceiling = db_to_gain(-6.0);
            // The down-sampling filter may ring a little above the ceiling.
            let limit = if os == 1 { 1.0001 } else { 1.1 };
            assert!(p <= ceiling * limit, "{os}x: {p}");
            assert!(p > ceiling * 0.9, "{os}x: {p}");
        }
    }

    /// Energy of `x` at `hz` (single-bin DFT, Hann window), relative to full scale, dB.
    fn bin_db(x: &[f32], hz: f32) -> f32 {
        let n = x.len();
        let (mut re, mut im, mut wsum) = (0.0f64, 0.0f64, 0.0f64);
        for (i, &v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos();
            let ph = TAU * hz * i as f32 / SR;
            re += (v * w * ph.cos()) as f64;
            im += (v * w * ph.sin()) as f64;
            wsum += w as f64;
        }
        let mag = 2.0 * (re * re + im * im).sqrt() / wsum;
        20.0 * (mag.max(1e-12)).log10() as f32
    }

    #[test]
    fn oversampling_keeps_aliasing_down() {
        // A 7 kHz sine clipped hard: its 5th harmonic (35 kHz) folds back to 13 kHz at 48 kHz.
        let alias = |os| {
            let mut s = only(Module::Clipper);
            s.clip.oversample = os;
            s.clip.knee = 0.0;
            s.clip.ceiling_db = -6.0;
            s.clip.gain_db = 12.0;
            let mut x = sine(7000.0, 0.5, 0.9);
            apply_fx(&s, SR, &mut x);
            bin_db(&x.left[4800..], 13_000.0)
        };
        let (plain, over) = (alias(1), alias(8));
        assert!(plain > -40.0, "no aliasing to remove? {plain}");
        assert!(over < plain - 30.0, "1x {plain} dB, 8x {over} dB");
        assert!(over < -50.0, "8x {over} dB");
    }

    #[test]
    fn drive_oversampling_keeps_aliasing_down() {
        let alias = |os| {
            let mut s = only(Module::Drive);
            s.drive.drive = 1.0;
            s.drive.tone_hz = 20_000.0;
            s.drive.oversample = os;
            let mut x = sine(7000.0, 0.5, 0.9);
            apply_fx(&s, SR, &mut x);
            bin_db(&x.left[4800..], 13_000.0)
        };
        let (plain, over) = (alias(1), alias(8));
        assert!(over < plain - 20.0, "1x {plain} dB, 8x {over} dB");
        assert!(over < -50.0, "8x {over} dB");
    }

    fn limiter(gain_db: f32, lookahead_s: f32) -> FxSettings {
        let mut s = only(Module::Limiter);
        s.limit.gain_db = gain_db;
        s.limit.ceiling_db = -1.0;
        s.limit.lookahead_s = lookahead_s;
        s
    }

    #[test]
    fn limiter_never_passes_its_ceiling() {
        let ceiling = db_to_gain(-1.0);
        for lookahead in [0.0, 0.0005, 0.001, 0.003] {
            for gain in [0.0, 6.0, 18.0] {
                let mut x = kick();
                apply_fx(&limiter(gain, lookahead), SR, &mut x);
                let p = peak(&x.left).max(peak(&x.right));
                assert!(p <= ceiling * 1.000_01, "{lookahead} s, +{gain} dB: {p}");
                assert!(x.left.iter().all(|v| v.is_finite()));
            }
        }
    }

    #[test]
    fn limiter_gain_alone_holds_the_ceiling() {
        // With look-ahead the gain is already down when a peak arrives: the safety clamp
        // after it only catches rounding.
        for lookahead in [0.0, 0.001, 0.003] {
            let s = limiter(12.0, lookahead);
            let mut lim = Limiter::new();
            lim.configure(&s.limit, SR);
            lim.reset();
            let ceiling = db_to_gain(-1.0);
            let k = kick();
            let p = k
                .left
                .iter()
                .zip(&k.right)
                .map(|(&l, &r)| lim.step([l, r])[0].abs())
                .fold(0.0f32, f32::max);
            assert!(p <= ceiling * 1.000_01, "{lookahead} s: {p}");
            assert!(p > ceiling * 0.97, "{lookahead} s: {p}");
        }
    }

    #[test]
    fn limiter_below_ceiling_is_a_delay() {
        let mut s = limiter(0.0, 0.001);
        s.limit.ceiling_db = 0.0;
        let x = sine(100.0, 0.2, 0.5);
        let mut y = x.clone();
        apply_fx(&s, SR, &mut y);
        let d = (0.001 * SR).round() as usize;
        for (a, b) in y.left[d..].iter().zip(&x.left) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn oversampler_latency_matches_its_impulse_response() {
        for factor in [1u8, 2, 4, 8] {
            let mut os = Oversampler::default();
            let y: Vec<f32> = (0..200)
                .map(|i| os.process(if i == 0 { 1.0 } else { 0.0 }, factor, &mut |v| v))
                .collect();
            // Centre of mass of the (symmetric) impulse response.
            let mass: f32 = y.iter().sum();
            let centre: f32 = y.iter().enumerate().map(|(i, v)| i as f32 * v).sum::<f32>() / mass;
            let expected = Oversampler::latency(factor);
            assert!(
                (centre - expected).abs() < 0.01,
                "{factor}x: {centre} vs {expected}"
            );
        }
    }

    #[test]
    fn aligned_fx_has_no_latency() {
        // Limiter below the ceiling (a pure delay) plus 4x Clipper well inside its linear part.
        let mut s = limiter(0.0, 0.002);
        s.limit.ceiling_db = 0.0;
        assert_eq!(s.latency_samples(SR), 96);
        let x = sine(100.0, 0.2, 0.3);
        let mut y = x.clone();
        apply_fx_aligned(&s, SR, &mut y);
        assert_eq!(y.len(), x.len());
        for (a, b) in y.left.iter().zip(&x.left) {
            assert!((a - b).abs() < 1e-5);
        }

        let mut s = only(Module::Clipper);
        s.clip.oversample = 4;
        s.limit = limiter(0.0, 0.001).limit;
        assert_eq!(s.latency_samples(SR), 48 + 46);
        let mut y = x.clone();
        apply_fx_aligned(&s, SR, &mut y);
        // The peak of a 100 Hz sine stays where it was (within the half-sample rounding).
        let at = |v: &[f32]| (0..480).max_by(|&i, &j| v[i].total_cmp(&v[j])).unwrap();
        assert!(at(&y.left).abs_diff(at(&x.left)) <= 1);
    }

    #[test]
    fn max_latency_bounds_every_setting() {
        for sr in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let max = FxSettings::max_latency_samples(sr);
            assert_eq!(
                max,
                (LIMIT_MAX_LOOKAHEAD_S * sr).round() as usize + 107,
                "{sr}"
            );
            let mut s = FxSettings::default();
            for m in [Module::Drive, Module::Clipper, Module::Limiter] {
                s.set_module_on(m, true);
            }
            for os in [1, 2, 4, 8] {
                for la in [0.0, 0.001, LIMIT_MAX_LOOKAHEAD_S] {
                    (s.drive.oversample, s.clip.oversample, s.limit.lookahead_s) = (os, os, la);
                    assert!(s.latency_samples(sr) <= max);
                }
            }
        }
    }

    #[test]
    fn latency_ignores_modules_that_are_off() {
        let mut s = only(Module::Clipper);
        s.clip.oversample = 8;
        assert_eq!(s.latency_samples(SR), 53);
        s.clip.on = false;
        assert_eq!(s.latency_samples(SR), 0);
    }

    #[test]
    fn limiter_lookahead_change_mid_stream_stays_bounded() {
        let mut chain = FxChain::new(SR);
        let ceiling = db_to_gain(-1.0);
        let k = kick();
        let mut p = 0.0f32;
        for (i, (&l, &r)) in k.left.iter().zip(&k.right).enumerate() {
            if i % 400 == 0 {
                let la = [0.0, 0.003, 0.001, 0.0002][(i / 400) % 4];
                chain.configure(&limiter(18.0, la));
            }
            let (a, b) = chain.process(l, r);
            p = p.max(a.abs()).max(b.abs());
        }
        assert!(p <= ceiling * 1.000_01, "{p}");
    }

    #[test]
    fn oversampler_passes_the_audio_band() {
        let mut os = Oversampler::default();
        let x = sine(10_000.0, 0.2, 0.5);
        let y: Vec<f32> = x
            .left
            .iter()
            .map(|&v| os.process(v, 8, &mut |s| s))
            .collect();
        let ratio = rms(&y[2000..]) / rms(&x.left[2000..]);
        assert!((ratio - 1.0).abs() < 0.02, "{ratio}");
    }

    #[test]
    fn glue_compresses_above_threshold() {
        let g = GlueFx {
            on: true,
            threshold_db: -20.0,
            ratio: 4.0,
            attack_s: 0.001,
            release_s: 0.05,
        };
        assert!((g.static_out_db(-40.0) + 40.0).abs() < 1e-4);
        assert!((g.static_out_db(0.0) + 15.0).abs() < 1e-3);
        let mut s = only(Module::Glue);
        s.glue = g;
        let mut x = sine(100.0, 0.5, 1.0);
        apply_fx(&s, SR, &mut x);
        let out_db = gain_to_db(peak(&x.left[12_000..]));
        assert!((out_db + 15.0).abs() < 1.5, "{out_db}");
    }

    #[test]
    fn transient_shapes_attack_and_sustain() {
        let k = kick();
        let early = 0..(0.01 * SR) as usize;
        let late = (0.15 * SR) as usize..(0.4 * SR) as usize;
        let mut punchy = only(Module::Transient);
        punchy.transient.attack_db = 12.0;
        punchy.transient.sustain_db = -12.0;
        punchy.transient.mix = 1.0;
        let mut x = k.clone();
        apply_fx(&punchy, SR, &mut x);
        assert!(rms(&x.left[early.clone()]) > rms(&k.left[early]) * 1.2);
        let (a, b) = (rms(&x.left[late.clone()]), rms(&k.left[late]));
        assert!(a < b * 0.8, "late {a} vs {b}");
    }

    #[test]
    fn drive_mix_zero_is_only_output_gain() {
        let mut s = only(Module::Drive);
        s.drive.mix = 0.0;
        s.drive.out_db = -6.0206;
        let k = kick();
        let mut x = k.clone();
        apply_fx(&s, SR, &mut x);
        for (a, b) in x.left.iter().zip(&k.left) {
            assert!((a - b * 0.5).abs() < 1e-5);
        }
    }

    #[test]
    fn loudness_of_a_full_scale_sine() {
        // BS.1770: a 0 dBFS 1 kHz sine in both channels reads about -0.0 LUFS... per channel
        // -3.01, summed over two channels +3.01: 0 LUFS.
        let x = sine(1000.0, 1.0, 1.0);
        let l = loudness_lufs(&x, SR);
        assert!(l.abs() < 0.3, "{l}");
    }
}
