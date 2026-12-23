//! Offline renderer: turns a [`KickPatch`] into a stereo one-shot kick.
//!
//! This is the only place that makes the kick. The plugin's render thread, the editor's
//! displays and the `kick-render` CLI all call it, so what you hear, what you see and what you
//! export are the same samples. It runs off the audio thread and may allocate.
//!
//! ```text
//! Synth tab
//! Body ───────┬──────────────────────── × body level ─┐
//!             └─► Rumble (reverb, drive, LP, duck) × rumble level ─┼─► sum ─► To Kick ─┐
//! Click (offset) ───────────────────── × click level ─┘                               │
//! Kick tab                                                                             ├─► auto gain ─► end fade
//! 12 sample slots (place, trim, fade, pitch, filters, drive, width) ──────────────────┘
//! ```
//!
//! The result comes in two parts with the same length: the **keyed** layers (those that
//! follow the played note) and the **fixed** ones. The voice plays the keyed part at the
//! key-follow rate and the fixed part as is; the kick is their sum.

use crate::body::{render_body, BodyParams};
use crate::click::{render_click, ClickParams};
use crate::dsp::{db_to_gain, OnePole, Svf, BUTTERWORTH_Q};
use crate::rumble::{render_rumble, RumbleParams};
use crate::sampler::{add_sample_layer, SampleSlot, SLOTS};

/// Longest kick the renderer produces.
pub const MAX_KICK_SECONDS: f32 = 3.0;
/// Shortest kick, so very short decays still give a usable one-shot.
pub const MIN_KICK_SECONDS: f32 = 0.05;
/// Fade-out at the end of the buffer, so a kick cut at the limit does not click.
pub const END_FADE_SECONDS: f32 = 0.01;
/// To Kick's low cut is off at or below this frequency.
pub const LOW_CUT_OFF_HZ: f32 = 10.0;
/// Auto gain brings the kick's peak to this level.
pub const AUTO_GAIN_TARGET_DB: f32 = -1.0;
/// Pivot of the To Kick tilt EQ.
const TILT_PIVOT_HZ: f32 = 1000.0;

/// One synth layer's slot in the layer mix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// The panel's power switch.
    pub on: bool,
    /// Linear gain.
    pub level: f32,
    pub mute: bool,
    pub solo: bool,
}

impl Layer {
    pub const fn at(level: f32) -> Self {
        Self {
            on: true,
            level,
            mute: false,
            solo: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerMix {
    pub click: Layer,
    pub body: Layer,
    pub rumble: Layer,
}

impl Default for LayerMix {
    fn default() -> Self {
        // The mockup's values: -6 dB, 0 dB, -9.5 dB.
        Self {
            click: Layer::at(0.501),
            body: Layer::at(1.0),
            rumble: Layer::at(0.335),
        }
    }
}

impl LayerMix {
    fn any_solo(&self) -> bool {
        self.click.solo || self.body.solo || self.rumble.solo
    }
}

/// The "To Kick" stage: shapes the summed synth layers on their way to the kick stack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToKick {
    /// The panel's power switch: off passes the layers through unchanged.
    pub on: bool,
    /// Linear gain.
    pub level: f32,
    /// Tilt EQ around 1 kHz, in dB: positive brightens, negative darkens.
    pub tilt_db: f32,
    /// High-pass cutoff, in Hz (12 dB/oct). At or below [`LOW_CUT_OFF_HZ`] it is bypassed.
    pub low_cut_hz: f32,
    /// Stereo width: 0.0 mono, 1.0 as rendered, up to 2.0 wider.
    pub width: f32,
    /// The Kick tab shows the synth layers as separate rows (otherwise one "Synth" row).
    pub per_layer: bool,
    /// Mute and solo of the "Synth" row in the Kick tab (all synth layers together).
    pub mute: bool,
    pub solo: bool,
}

impl Default for ToKick {
    fn default() -> Self {
        // The mockup's values: 0 dB, +1 dB tilt, 20 Hz low cut, mono.
        Self {
            on: true,
            level: 1.0,
            tilt_db: 1.0,
            low_cut_hz: 20.0,
            width: 0.0,
            per_layer: false,
            mute: false,
            solo: false,
        }
    }
}

/// Everything that shapes the rendered kick. Velocity and output gain are applied at
/// playback, not here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KickPatch {
    pub body: BodyParams,
    pub click: ClickParams,
    pub rumble: RumbleParams,
    pub mix: LayerMix,
    pub to_kick: ToKick,
    /// The synth layers follow the played note (Body panel's "Key track").
    pub synth_keyed: bool,
    pub slots: [SampleSlot; SLOTS],
    /// Normalise the kick's peak to [`AUTO_GAIN_TARGET_DB`].
    pub auto_gain: bool,
}

impl KickPatch {
    /// Fundamental the kick settles on, in Hz. Key follow tunes this to the played note.
    pub fn root_hz(&self) -> f32 {
        self.body.end_hz
    }

    /// Is any row soloed, anywhere in the stack?
    fn any_solo(&self) -> bool {
        self.mix.any_solo()
            || self.to_kick.solo
            || self
                .slots
                .iter()
                .any(|s| s.sample.is_some() && s.settings.solo)
    }

    /// Effective gains (click, body, rumble) after power, mute and solo, including the
    /// Kick tab's "Synth" row and soloed samples.
    pub fn synth_gains(&self) -> (f32, f32, f32) {
        let any_solo = self.any_solo();
        let gain = |l: &Layer| {
            let soloed = !any_solo || l.solo || self.to_kick.solo;
            if !l.on || l.mute || self.to_kick.mute || !soloed {
                0.0
            } else {
                l.level.max(0.0)
            }
        };
        (
            gain(&self.mix.click),
            gain(&self.mix.body),
            gain(&self.mix.rumble),
        )
    }

    /// Is this sample slot heard (has a sample, not muted, not silenced by a solo)?
    pub fn slot_audible(&self, i: usize) -> bool {
        let s = &self.slots[i];
        s.sample.is_some() && !s.settings.mute && (!self.any_solo() || s.settings.solo)
    }

    /// Number of slots holding a sample.
    pub fn used_slots(&self) -> usize {
        self.slots.iter().filter(|s| s.sample.is_some()).count()
    }

    /// Where body and click start, in seconds: the earlier one starts at 0.
    fn starts(&self) -> (f32, f32) {
        let offset = self.click.offset_s;
        (offset.min(0.0).abs(), offset.max(0.0))
    }

    /// End of the synth layers, in seconds (0 if none is heard).
    fn synth_end(&self) -> f32 {
        let (click_gain, body_gain, rumble_gain) = self.synth_gains();
        let (body_start, click_start) = self.starts();
        let mut end: f32 = 0.0;
        if body_gain > 0.0 {
            end = end.max(body_start + self.body.length_seconds());
        }
        if click_gain > 0.0 {
            end = end.max(click_start + self.click.length_seconds());
        }
        if rumble_gain > 0.0 && self.rumble.send > 0.0 {
            // The body feeds the reverb mostly during its first few time constants.
            let feed = (self.body.decay_s * 3.0).min(self.body.length_seconds());
            end = end.max(body_start + feed + self.rumble.tail_seconds());
        }
        end
    }

    /// Rendered length in seconds: until every audible layer has ended, clamped.
    pub fn length_seconds(&self) -> f32 {
        let mut end = self.synth_end();
        for (i, slot) in self.slots.iter().enumerate() {
            if self.slot_audible(i) {
                end = end.max(slot.end_s());
            }
        }
        end.clamp(MIN_KICK_SECONDS, MAX_KICK_SECONDS)
    }
}

/// Each synth layer as it enters the sum (after level, mute and solo; mono mid for the
/// click), for the editor's display. Same length as the kick.
#[derive(Debug, Clone, Default)]
pub struct LayerRenders {
    pub body: Vec<f32>,
    pub click: Vec<f32>,
    pub rumble: Vec<f32>,
}

/// A rendered stereo kick.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StereoKick {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl StereoKick {
    fn silent(len: usize) -> Self {
        Self {
            left: vec![0.0; len],
            right: vec![0.0; len],
        }
    }

    pub fn len(&self) -> usize {
        self.left.len()
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    pub fn as_kick(&self) -> Kick<'_> {
        Kick {
            left: &self.left,
            right: &self.right,
        }
    }

    /// (L + R) / 2.
    pub fn mid(&self) -> Vec<f32> {
        self.left
            .iter()
            .zip(&self.right)
            .map(|(l, r)| (l + r) * 0.5)
            .collect()
    }

    /// Largest absolute sample of either channel.
    pub fn peak(&self) -> f32 {
        self.left
            .iter()
            .chain(&self.right)
            .fold(0.0f32, |m, s| m.max(s.abs()))
    }

    fn scale(&mut self, g: f32) {
        for s in self.left.iter_mut().chain(self.right.iter_mut()) {
            *s *= g;
        }
    }
}

/// A borrowed stereo kick, as the voice plays it.
#[derive(Debug, Clone, Copy)]
pub struct Kick<'a> {
    pub left: &'a [f32],
    pub right: &'a [f32],
}

impl Kick<'_> {
    pub const EMPTY: Kick<'static> = Kick {
        left: &[],
        right: &[],
    };

    pub fn len(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The kick in two parts of the same length; the kick is `fixed + keyed`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KickParts {
    /// Layers played as rendered.
    pub fixed: StereoKick,
    /// Layers that follow the played note.
    pub keyed: StereoKick,
}

impl KickParts {
    pub fn len(&self) -> usize {
        self.fixed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fixed.is_empty()
    }

    pub fn as_parts(&self) -> Parts<'_> {
        Parts {
            fixed: self.fixed.as_kick(),
            keyed: self.keyed.as_kick(),
        }
    }

    /// The kick: fixed + keyed, sample by sample.
    pub fn sum(&self) -> StereoKick {
        let add = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x + y).collect();
        StereoKick {
            left: add(&self.fixed.left, &self.keyed.left),
            right: add(&self.fixed.right, &self.keyed.right),
        }
    }
}

/// Borrowed [`KickParts`], as the voice plays them.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    pub fixed: Kick<'a>,
    pub keyed: Kick<'a>,
}

impl Parts<'_> {
    pub const EMPTY: Parts<'static> = Parts {
        fixed: Kick::EMPTY,
        keyed: Kick::EMPTY,
    };

    /// Length in samples at rate 1.
    pub fn len(&self) -> usize {
        self.fixed.len().max(self.keyed.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The synth layers (after To Kick), only the first `len` samples: for the clone's search.
pub(crate) fn render_synth_head(patch: &KickPatch, sample_rate: f32, len: usize) -> StereoKick {
    render_synth(patch, sample_rate, len, None)
}

/// Renders the synth layers (after To Kick) into a stereo buffer of `len` samples.
fn render_synth(
    patch: &KickPatch,
    sample_rate: f32,
    len: usize,
    layers: Option<&mut LayerRenders>,
) -> StereoKick {
    let (click_gain, body_gain, rumble_gain) = patch.synth_gains();
    let mut out = StereoKick::silent(len);
    if click_gain == 0.0 && body_gain == 0.0 && rumble_gain == 0.0 {
        if let Some(layers) = layers {
            *layers = LayerRenders {
                body: vec![0.0; len],
                click: vec![0.0; len],
                rumble: vec![0.0; len],
            };
        }
        return out;
    }
    let (body_start, click_start) = patch.starts();
    let body_start = (body_start * sample_rate) as usize;
    let click_start = (click_start * sample_rate) as usize;

    // Raw body (level 1): it also feeds the rumble, which is independent of the body fader.
    let mut body = vec![0.0; len];
    if body_start < len {
        render_body(&patch.body, sample_rate, &mut body[body_start..]);
    }

    let mut rumble = vec![0.0; len];
    if rumble_gain > 0.0 {
        render_rumble(&patch.rumble, sample_rate, &body, &mut rumble);
    }

    let (mut click_l, mut click_r) = (vec![0.0; len], vec![0.0; len]);
    if click_gain > 0.0 && click_start < len {
        render_click(
            &patch.click,
            sample_rate,
            &mut click_l[click_start..],
            &mut click_r[click_start..],
        );
    }

    for i in 0..len {
        let mono = body[i] * body_gain + rumble[i] * rumble_gain;
        out.left[i] = mono + click_l[i] * click_gain;
        out.right[i] = mono + click_r[i] * click_gain;
    }

    if patch.to_kick.on {
        apply_to_kick(&patch.to_kick, sample_rate, &mut out.left, &mut out.right);
    }

    if let Some(layers) = layers {
        for s in body.iter_mut() {
            *s *= body_gain;
        }
        for s in rumble.iter_mut() {
            *s *= rumble_gain;
        }
        let click = click_l
            .iter()
            .zip(&click_r)
            .map(|(l, r)| (l + r) * 0.5 * click_gain)
            .collect();
        *layers = LayerRenders {
            body,
            click,
            rumble,
        };
    }
    out
}

fn render(patch: &KickPatch, sample_rate: f32, layers: Option<&mut LayerRenders>) -> KickParts {
    let len = ((patch.length_seconds() * sample_rate) as usize).max(1);

    let synth = render_synth(patch, sample_rate, len, layers);
    let (mut fixed, mut keyed) = if patch.synth_keyed {
        (StereoKick::silent(len), synth)
    } else {
        (synth, StereoKick::silent(len))
    };

    for (i, slot) in patch.slots.iter().enumerate() {
        if !patch.slot_audible(i) {
            continue;
        }
        let part = if slot.settings.key_follow {
            &mut keyed
        } else {
            &mut fixed
        };
        add_sample_layer(slot, sample_rate, 1.0, &mut part.left, &mut part.right);
    }

    let mut parts = KickParts { fixed, keyed };

    if patch.auto_gain {
        let peak = parts.sum().peak();
        if peak > 1.0e-6 {
            let g = db_to_gain(AUTO_GAIN_TARGET_DB) / peak;
            parts.fixed.scale(g);
            parts.keyed.scale(g);
        }
    }

    // Linear fade-out over the last few milliseconds, ending exactly at zero.
    let fade = ((END_FADE_SECONDS * sample_rate) as usize).clamp(1, len);
    for part in [&mut parts.fixed, &mut parts.keyed] {
        for i in 0..fade {
            let g = 1.0 - (i + 1) as f32 / fade as f32;
            part.left[len - fade + i] *= g;
            part.right[len - fade + i] *= g;
        }
    }
    parts
}

fn apply_to_kick(p: &ToKick, sample_rate: f32, left: &mut [f32], right: &mut [f32]) {
    // Tilt: split at the pivot with a one-pole and weight the halves (±tilt/2 dB each).
    let lo_gain = 10f32.powf(-p.tilt_db / 40.0);
    let hi_gain = 10f32.powf(p.tilt_db / 40.0);
    let mut tilt = [
        OnePole::new(TILT_PIVOT_HZ, sample_rate),
        OnePole::new(TILT_PIVOT_HZ, sample_rate),
    ];
    let mut low_cut = [
        Svf::new(p.low_cut_hz, BUTTERWORTH_Q, sample_rate),
        Svf::new(p.low_cut_hz, BUTTERWORTH_Q, sample_rate),
    ];
    let width = p.width.clamp(0.0, 2.0);
    let use_tilt = p.tilt_db != 0.0;
    let use_low_cut = p.low_cut_hz > LOW_CUT_OFF_HZ;

    for (l, r) in left.iter_mut().zip(right.iter_mut()) {
        let mut ch = [*l, *r];
        for c in 0..2 {
            if use_tilt {
                let low = tilt[c].tick(ch[c]);
                ch[c] = low * lo_gain + (ch[c] - low) * hi_gain;
            }
            if use_low_cut {
                ch[c] = low_cut[c].highpass(ch[c]);
            }
        }
        let mid = (ch[0] + ch[1]) * 0.5;
        let side = (ch[0] - ch[1]) * 0.5 * width;
        *l = (mid + side) * p.level;
        *r = (mid - side) * p.level;
    }
}

/// The kick in its fixed and keyed parts, as the plugin plays it.
pub fn render_kick_parts(patch: &KickPatch, sample_rate: f32) -> KickParts {
    render(patch, sample_rate, None)
}

/// The kick (fixed + keyed), as exported.
pub fn render_kick(patch: &KickPatch, sample_rate: f32) -> StereoKick {
    render(patch, sample_rate, None).sum()
}

/// The synth layers alone, as they enter the sum (after the layer mix and To Kick; no
/// samples, no auto gain): what "Bounce synth to slot" puts into a sample slot. `None` when no
/// synth layer is heard (the Synth row muted, or every layer off).
pub fn render_synth_bounce(patch: &KickPatch, sample_rate: f32) -> Option<StereoKick> {
    let mut synth = patch.clone();
    for slot in synth.slots.iter_mut() {
        slot.sample = None;
    }
    synth.auto_gain = false;
    let (click, body, rumble) = synth.synth_gains();
    if click + body + rumble <= 0.0 {
        return None;
    }
    Some(render_kick(&synth, sample_rate))
}

/// The kick plus each synth layer separately, for the editor's display.
pub fn render_kick_layers(patch: &KickPatch, sample_rate: f32) -> (StereoKick, LayerRenders) {
    let mut layers = LayerRenders::default();
    let parts = render(patch, sample_rate, Some(&mut layers));
    (parts.sum(), layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn body_only() -> KickPatch {
        KickPatch {
            mix: LayerMix {
                click: Layer {
                    mute: true,
                    ..Layer::at(1.0)
                },
                body: Layer::at(1.0),
                rumble: Layer {
                    mute: true,
                    ..Layer::at(1.0)
                },
            },
            to_kick: ToKick {
                tilt_db: 0.0,
                low_cut_hz: 0.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn energy(x: &[f32]) -> f32 {
        x.iter().map(|s| s * s).sum()
    }

    #[test]
    fn bounced_synth_in_a_slot_sounds_like_the_synth() {
        use crate::{Sample, SampleRef, SampleSlot, SlotSettings};
        for (keyed, auto_gain) in [(false, false), (true, true)] {
            let mut patch = KickPatch {
                synth_keyed: keyed,
                auto_gain,
                ..Default::default()
            };
            patch.mix.rumble.on = true;
            let before = render_kick_parts(&patch, SR);

            let b = render_synth_bounce(&patch, SR).unwrap();
            let sample: SampleRef = Sample::new("Synth bounce", SR, b.left, b.right).into();
            let seconds = sample.seconds();
            patch.slots[3] = SampleSlot {
                sample: Some(sample),
                settings: SlotSettings {
                    key_follow: keyed,
                    length_s: seconds,
                    fade_out_s: 0.0,
                    ..Default::default()
                },
            };
            patch.to_kick.mute = true;
            assert!(render_synth_bounce(&patch, SR).is_none(), "muted synth");
            let after = render_kick_parts(&patch, SR);

            assert_eq!(before.fixed.len(), after.fixed.len());
            // The end fade runs twice on the bounce: compare up to it.
            let n = before.fixed.len() - (END_FADE_SECONDS * SR) as usize;
            for (a, b) in [(&before.fixed, &after.fixed), (&before.keyed, &after.keyed)] {
                for i in 0..n {
                    assert!((a.left[i] - b.left[i]).abs() < 1e-5, "{keyed} sample {i}");
                    assert!((a.right[i] - b.right[i]).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn ends_at_silence_and_is_finite() {
        for decay_s in [0.02, 0.22, 2.0] {
            let mut p = KickPatch::default();
            p.body.decay_s = decay_s;
            let k = render_kick(&p, SR);
            assert_eq!(*k.left.last().unwrap(), 0.0);
            assert_eq!(*k.right.last().unwrap(), 0.0);
            assert!(k.left.iter().chain(&k.right).all(|s| s.is_finite()));
        }
    }

    #[test]
    fn length_covers_every_audible_layer() {
        let p = KickPatch::default();
        let with_rumble = p.length_seconds();
        let mut no_rumble = p.clone();
        no_rumble.mix.rumble.mute = true;
        assert!(with_rumble > no_rumble.length_seconds());
        assert!(with_rumble <= MAX_KICK_SECONDS);

        let mut silent = p.clone();
        silent.mix.click.mute = true;
        silent.mix.body.mute = true;
        silent.mix.rumble.mute = true;
        assert_eq!(silent.length_seconds(), MIN_KICK_SECONDS);
        assert!(render_kick(&silent, SR).left.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn body_only_matches_the_body_layer() {
        // No tilt, no low cut, mono, level 1: the kick is exactly the body.
        let p = body_only();
        let k = render_kick(&p, SR);
        let mut body = vec![0.0; k.len()];
        render_body(&p.body, SR, &mut body);
        let fade = (END_FADE_SECONDS * SR) as usize;
        let n = k.len() - fade;
        assert_eq!(k.left, k.right);
        let err: f32 = k.left[..n]
            .iter()
            .zip(&body[..n])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(err < 1e-6, "max error {err}");
    }

    #[test]
    fn to_kick_off_passes_through() {
        let mut p = body_only();
        p.to_kick = ToKick {
            on: false,
            level: 0.1,
            tilt_db: 6.0,
            low_cut_hz: 200.0,
            ..Default::default()
        };
        assert_eq!(render_kick(&p, SR), render_kick(&body_only(), SR));
    }

    #[test]
    fn mute_and_solo() {
        let mut p = KickPatch::default();
        p.mix.body.solo = true;
        assert_eq!(p.synth_gains(), (0.0, 1.0, 0.0));
        p.mix.click.solo = true;
        assert_eq!(p.synth_gains().1, 1.0);
        assert!(p.synth_gains().0 > 0.0);
        p.mix.body.mute = true;
        assert_eq!(p.synth_gains().1, 0.0);
        p.mix.body.mute = false;
        p.mix.body.on = false;
        assert_eq!(p.synth_gains().1, 0.0);
    }

    #[test]
    fn layer_level_scales_its_layer() {
        let full = render_kick(&body_only(), SR);
        let mut half = body_only();
        half.mix.body.level = 0.5;
        let half = render_kick(&half, SR);
        for (a, b) in full.left.iter().zip(&half.left) {
            assert!((a * 0.5 - b).abs() < 1e-6);
        }
    }

    #[test]
    fn click_offset_shifts_the_body() {
        let mut p = body_only();
        p.mix.click.mute = false;
        p.click.offset_s = -0.002; // click leads: body starts 2 ms later
        let (_, layers) = render_kick_layers(&p, SR);
        let first_body = layers.body.iter().position(|&s| s != 0.0).unwrap();
        assert!((first_body as isize - (0.002 * SR) as isize).abs() <= 1);
        let first_click = layers.click.iter().position(|&s| s != 0.0).unwrap();
        assert!(first_click <= 1);
    }

    #[test]
    fn width_zero_is_mono() {
        let mut p = KickPatch::default();
        p.click.width = 1.0;
        p.to_kick.width = 0.0;
        let k = render_kick(&p, SR);
        assert_eq!(k.left, k.right);
        p.to_kick.width = 1.0;
        let k = render_kick(&p, SR);
        assert_ne!(k.left, k.right);
    }

    #[test]
    fn tilt_and_low_cut_change_the_balance() {
        let base = render_kick(&KickPatch::default(), SR).mid();
        let mut dark = KickPatch::default();
        dark.to_kick.tilt_db = -6.0;
        let mut bright = KickPatch::default();
        bright.to_kick.tilt_db = 6.0;
        // Brightness: energy of the first difference relative to the signal's energy.
        let hf =
            |x: &[f32]| energy(&x.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()) / energy(x);
        assert!(hf(&render_kick(&dark, SR).mid()) < hf(&base));
        assert!(hf(&render_kick(&bright, SR).mid()) > hf(&base));

        let mut cut = KickPatch::default();
        cut.to_kick.low_cut_hz = 150.0;
        assert!(energy(&render_kick(&cut, SR).mid()) < energy(&base) * 0.5);
    }

    #[test]
    fn rumble_adds_a_tail() {
        let p = KickPatch::default();
        let (k, layers) = render_kick_layers(&p, SR);
        let tail = (0.8 * SR) as usize..(1.2 * SR) as usize;
        assert!(energy(&layers.rumble[tail.clone()]) > 0.0);
        assert!(energy(&layers.rumble[tail.clone()]) > energy(&layers.body[tail.clone()]));
        assert!(energy(&k.mid()[tail]) > 0.0);
    }

    fn with_sample(p: &mut KickPatch, slot: usize, hz: f32, key_follow: bool) {
        use crate::sample::Sample;
        let x: Vec<f32> = (0..(0.3 * SR) as usize)
            .map(|i| (std::f32::consts::TAU * hz * i as f32 / SR).sin() * 0.5)
            .collect();
        p.slots[slot].sample = Some(Sample::new("s", SR, x.clone(), x).into());
        p.slots[slot].settings.key_follow = key_follow;
    }

    #[test]
    fn parts_sum_to_the_kick_and_split_by_key_follow() {
        let mut p = KickPatch::default();
        with_sample(&mut p, 0, 60.0, true);
        with_sample(&mut p, 3, 90.0, false);
        let parts = render_kick_parts(&p, SR);
        assert_eq!(parts.sum(), render_kick(&p, SR));
        assert_eq!(parts.fixed.len(), parts.keyed.len());
        // Synth (not keyed) + slot 3 are fixed; slot 0 is keyed.
        assert!(parts.keyed.peak() > 0.4 && parts.keyed.peak() < 0.6);

        p.synth_keyed = true;
        p.slots[3].settings.key_follow = true;
        let parts = render_kick_parts(&p, SR);
        assert_eq!(parts.fixed.peak(), 0.0);
    }

    #[test]
    fn samples_extend_the_kick_and_solo_silences_the_rest() {
        let mut p = body_only();
        with_sample(&mut p, 5, 80.0, false);
        p.slots[5].settings.start_s = 2.0;
        p.slots[5].settings.length_s = 0.3;
        assert!((p.length_seconds() - 2.3).abs() < 1e-3);

        p.slots[5].settings.solo = true;
        assert_eq!(p.synth_gains(), (0.0, 0.0, 0.0));
        let k = render_kick(&p, SR);
        assert!(k.left[..(1.9 * SR) as usize].iter().all(|&v| v == 0.0));

        p.slots[5].settings.solo = false;
        p.slots[5].settings.mute = true;
        // Back to the body alone (its tail reaches -80 dB at about 2.03 s).
        assert!(p.length_seconds() < 2.1);
    }

    #[test]
    fn synth_row_mute_and_solo() {
        let mut p = KickPatch::default();
        with_sample(&mut p, 0, 80.0, false);
        p.to_kick.mute = true;
        assert_eq!(p.synth_gains(), (0.0, 0.0, 0.0));
        p.to_kick.mute = false;
        p.to_kick.solo = true;
        assert!(p.synth_gains().1 > 0.0);
        assert!(!p.slot_audible(0));
    }

    #[test]
    fn auto_gain_sets_the_peak() {
        let mut p = KickPatch::default();
        with_sample(&mut p, 0, 60.0, false);
        p.slots[0].settings.volume_db = 12.0;
        p.auto_gain = true;
        let peak = render_kick(&p, SR).peak();
        assert!(
            (crate::gain_to_db(peak) - AUTO_GAIN_TARGET_DB).abs() < 0.01,
            "{peak}"
        );
    }

    #[test]
    fn deterministic() {
        let p = KickPatch::default();
        assert_eq!(render_kick(&p, SR), render_kick(&p, SR));
    }
}
