//! Plugin parameters.
//!
//! Two kinds:
//! - **Render parameters** shape the kick buffer. The render thread reads them and re-renders;
//!   a change is heard from the next hit on. They have no smoothers.
//! - **Playback parameters** (velocity, output) act on the audio thread in real time.
//!
//! The Kick tab's audio lives in [`SampleBank`] (persisted with the state); each of its 12
//! slots has a [`SlotParams`] set here.

use kick_core::sampler::{HIGHPASS_OFF_HZ, LOWPASS_OFF_HZ};
use kick_core::{
    BodyParams, ClickParams, ClickSource, FadeCurve, KickPatch, Layer, LayerMix, RumbleParams,
    SampleSlot, SlotSettings, Space, ToKick, Wave, LOW_CUT_OFF_HZ, SLOTS,
};
use nih_plug::prelude::*;
use nih_plug_vizia::ViziaState;
use std::sync::{Arc, RwLock};

use crate::editor;
use crate::fx_params::FxParams;
use crate::samples::SampleBank;
use crate::tuning;

/// Fade shape, as shown in the inspector.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curve {
    #[name = "Lin"]
    Linear,
    #[name = "Exp"]
    Exponential,
    #[name = "S"]
    Smooth,
    #[name = "Log"]
    Logarithmic,
}

impl From<Curve> for FadeCurve {
    fn from(c: Curve) -> Self {
        match c {
            Curve::Linear => FadeCurve::Linear,
            Curve::Exponential => FadeCurve::Exponential,
            Curve::Smooth => FadeCurve::SCurve,
            Curve::Logarithmic => FadeCurve::Logarithmic,
        }
    }
}

/// One Kick-tab slot. IDs get the slot number appended (`slot_vol_3`).
#[derive(Params)]
pub struct SlotParams {
    #[id = "slot_mute"]
    pub mute: BoolParam,
    #[id = "slot_solo"]
    pub solo: BoolParam,
    #[id = "slot_key"]
    pub key_follow: BoolParam,
    /// Keep this layer when randomising.
    #[id = "slot_lock"]
    pub lock: BoolParam,
    #[id = "slot_start"]
    pub start_ms: FloatParam,
    #[id = "slot_trim"]
    pub trim_ms: FloatParam,
    #[id = "slot_len"]
    pub length_ms: FloatParam,
    #[id = "slot_fin"]
    pub fade_in_ms: FloatParam,
    #[id = "slot_fin_curve"]
    pub fade_in_curve: EnumParam<Curve>,
    #[id = "slot_fout"]
    pub fade_out_ms: FloatParam,
    #[id = "slot_fout_curve"]
    pub fade_out_curve: EnumParam<Curve>,
    #[id = "slot_vol"]
    pub volume: FloatParam,
    #[id = "slot_pitch"]
    pub pitch_st: FloatParam,
    #[id = "slot_lp"]
    pub lowpass: FloatParam,
    #[id = "slot_hp"]
    pub highpass: FloatParam,
    #[id = "slot_drive"]
    pub drive: FloatParam,
    #[id = "slot_width"]
    pub width: FloatParam,
}

impl SlotParams {
    fn new(number: usize) -> Self {
        let d = SlotSettings::default();
        let n = |name: &str| format!("{number:02} {name}");
        Self {
            mute: BoolParam::new(n("Mute"), d.mute),
            solo: BoolParam::new(n("Solo"), d.solo),
            key_follow: BoolParam::new(n("Key Follow"), d.key_follow),
            lock: BoolParam::new(n("Lock"), false),
            start_ms: FloatParam::new(
                n("Start"),
                d.start_s * 1000.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: 1000.0,
                },
            )
            .with_unit(" ms")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            trim_ms: ms(&n("Trim"), d.trim_s * 1000.0, 0.0, 2000.0, 1),
            length_ms: ms(&n("Length"), d.length_s * 1000.0, 5.0, 3000.0, 0),
            fade_in_ms: ms(&n("Fade In"), d.fade_in_s * 1000.0, 0.0, 500.0, 1),
            fade_in_curve: EnumParam::new(n("Fade In Curve"), Curve::Linear),
            fade_out_ms: ms(&n("Fade Out"), d.fade_out_s * 1000.0, 0.0, 1000.0, 1),
            fade_out_curve: EnumParam::new(n("Fade Out Curve"), Curve::Exponential),
            volume: FloatParam::new(
                n("Volume"),
                d.volume_db,
                FloatRange::Linear {
                    min: -40.0,
                    max: 12.0,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(signed(1))
            .with_string_to_value(strip_unit("dB")),
            pitch_st: FloatParam::new(
                n("Pitch"),
                d.pitch_st,
                FloatRange::Linear {
                    min: -24.0,
                    max: 24.0,
                },
            )
            .with_unit(" st")
            .with_value_to_string(signed(1))
            .with_string_to_value(strip_unit("st")),
            lowpass: switchable_hz(&n("Low-pass"), d.lowpass_hz, 20.0, LOWPASS_OFF_HZ, false),
            highpass: switchable_hz(
                &n("High-pass"),
                d.highpass_hz,
                HIGHPASS_OFF_HZ,
                2000.0,
                true,
            ),
            drive: percent(&n("Drive"), d.drive),
            width: width(&n("Width"), d.width),
        }
    }

    fn settings(&self) -> SlotSettings {
        SlotSettings {
            mute: self.mute.value(),
            solo: self.solo.value(),
            key_follow: self.key_follow.value(),
            start_s: self.start_ms.value() * 0.001,
            trim_s: self.trim_ms.value() * 0.001,
            length_s: self.length_ms.value() * 0.001,
            fade_in_s: self.fade_in_ms.value() * 0.001,
            fade_in_curve: self.fade_in_curve.value().into(),
            fade_out_s: self.fade_out_ms.value() * 0.001,
            fade_out_curve: self.fade_out_curve.value().into(),
            volume_db: self.volume.value(),
            pitch_st: self.pitch_st.value(),
            lowpass_hz: self.lowpass.value(),
            highpass_hz: self.highpass.value(),
            drive: self.drive.value(),
            width: self.width.value(),
        }
    }
}

/// Body oscillator shape.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyWave {
    Sine,
    #[name = "Tri"]
    Triangle,
}

/// Click source. "Sample" (a dropped WAV) comes with the Kick tab, M3.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickKind {
    Noise,
    Blip,
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RumbleSpace {
    Room,
    Hall,
    Plate,
}

/// How the synth layers reach the Kick tab's stack.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToKickMode {
    #[name = "As 1 layer"]
    OneLayer,
    #[name = "Per layer"]
    PerLayer,
}

/// Power switch, mute and solo of one synth layer.
#[derive(Params)]
pub struct LayerSwitches {
    #[id = "on"]
    pub on: BoolParam,
    #[id = "mute"]
    pub mute: BoolParam,
    #[id = "solo"]
    pub solo: BoolParam,
}

impl LayerSwitches {
    fn new(layer: &str) -> Self {
        Self {
            on: BoolParam::new(format!("{layer} On"), true),
            mute: BoolParam::new(format!("{layer} Mute"), false),
            solo: BoolParam::new(format!("{layer} Solo"), false),
        }
    }

    fn layer(&self, level: &FloatParam) -> Layer {
        Layer {
            on: self.on.value(),
            level: level.value(),
            mute: self.mute.value(),
            solo: self.solo.value(),
        }
    }
}

#[derive(Params)]
pub struct KickSurgeonParams {
    // ---- render: body layer
    #[id = "body_wave"]
    pub body_wave: EnumParam<BodyWave>,
    #[id = "body_start"]
    pub start_hz: FloatParam,
    #[id = "body_end"]
    pub end_hz: FloatParam,
    /// Keep the body's end pitch (the kick's note) on the nearest semitone.
    #[id = "tune_snap"]
    pub tune_snap: BoolParam,
    #[id = "body_sweep"]
    pub sweep_ms: FloatParam,
    #[id = "body_curve"]
    pub curve: FloatParam,
    #[id = "body_decay"]
    pub decay_ms: FloatParam,
    #[id = "body_drive"]
    pub drive: FloatParam,
    /// Level of the body layer in the layer mix.
    #[id = "body_level"]
    pub body_level: FloatParam,
    #[nested(id_prefix = "body")]
    pub body_switches: LayerSwitches,

    // ---- render: click layer
    #[id = "click_source"]
    pub click_source: EnumParam<ClickKind>,
    #[id = "click_tone"]
    pub click_tone: FloatParam,
    #[id = "click_decay"]
    pub click_decay_ms: FloatParam,
    #[id = "click_level"]
    pub click_level: FloatParam,
    #[id = "click_offset"]
    pub click_offset_ms: FloatParam,
    #[id = "click_hp"]
    pub click_hp: FloatParam,
    #[id = "click_width"]
    pub click_width: FloatParam,
    #[nested(id_prefix = "click")]
    pub click_switches: LayerSwitches,

    // ---- render: rumble layer
    #[id = "rumble_space"]
    pub rumble_space: EnumParam<RumbleSpace>,
    #[id = "rumble_send"]
    pub rumble_send: FloatParam,
    #[id = "rumble_decay"]
    pub rumble_decay_s: FloatParam,
    #[id = "rumble_drive"]
    pub rumble_drive: FloatParam,
    #[id = "rumble_lowpass"]
    pub rumble_lowpass: FloatParam,
    #[id = "rumble_duck"]
    pub rumble_duck: FloatParam,
    #[id = "rumble_release"]
    pub rumble_release_ms: FloatParam,
    #[id = "rumble_level"]
    pub rumble_level: FloatParam,
    #[nested(id_prefix = "rumble")]
    pub rumble_switches: LayerSwitches,

    // ---- render: to kick
    #[id = "tokick_on"]
    pub to_kick_on: BoolParam,
    #[id = "tokick_mode"]
    pub to_kick_mode: EnumParam<ToKickMode>,
    #[id = "tokick_level"]
    pub to_kick_level: FloatParam,
    #[id = "tokick_tilt"]
    pub to_kick_tilt: FloatParam,
    #[id = "tokick_lowcut"]
    pub to_kick_low_cut: FloatParam,
    #[id = "tokick_width"]
    pub to_kick_width: FloatParam,

    /// Mute and solo of the "Synth" row in the Kick tab (all synth layers together).
    #[id = "synth_mute"]
    pub synth_mute: BoolParam,
    #[id = "synth_solo"]
    pub synth_solo: BoolParam,
    /// Keep the synth layers when randomising.
    #[id = "synth_lock"]
    pub synth_lock: BoolParam,

    // ---- render: Kick tab
    #[nested(array, group = "Slot")]
    pub slots: [SlotParams; SLOTS],
    /// Normalise the summed kick's peak.
    #[id = "auto_gain"]
    pub auto_gain: BoolParam,
    /// The audio in each slot. Written by the editor, read by the render thread.
    #[persist = "samples"]
    pub samples: Arc<RwLock<SampleBank>>,

    // ---- playback
    /// FX tab: the effect chain on the summed kick.
    #[nested(group = "FX")]
    pub fx: FxParams,
    /// The synth layers follow the played MIDI note (Body panel's "Key track"; the root is the
    /// body's end pitch). Sample slots have their own Key Follow.
    #[id = "key_follow"]
    pub key_follow: BoolParam,
    #[id = "velocity_sens"]
    pub velocity_sens: FloatParam,
    #[id = "output"]
    pub output_gain: FloatParam,

    /// Editor window size and scale, saved with the project.
    #[persist = "editor-state"]
    pub editor_state: Arc<ViziaState>,
}

impl KickSurgeonParams {
    /// The body's end pitch as heard: on the nearest semitone when Tune Snap is on.
    pub fn tuned_end_hz(&self) -> f32 {
        let hz = self.end_hz.value();
        if self.tune_snap.value() {
            tuning::snapped(hz)
        } else {
            hz
        }
    }

    /// The current render parameters. Safe to call from any thread.
    pub fn patch(&self) -> KickPatch {
        KickPatch {
            body: BodyParams {
                wave: match self.body_wave.value() {
                    BodyWave::Sine => Wave::Sine,
                    BodyWave::Triangle => Wave::Triangle,
                },
                start_hz: self.start_hz.value(),
                end_hz: self.tuned_end_hz(),
                sweep_s: self.sweep_ms.value() * 0.001,
                curve: self.curve.value(),
                decay_s: self.decay_ms.value() * 0.001,
                drive: self.drive.value(),
            },
            click: ClickParams {
                source: match self.click_source.value() {
                    ClickKind::Noise => ClickSource::Noise,
                    ClickKind::Blip => ClickSource::Blip,
                },
                tone_hz: self.click_tone.value(),
                decay_s: self.click_decay_ms.value() * 0.001,
                offset_s: self.click_offset_ms.value() * 0.001,
                hp_hz: self.click_hp.value(),
                width: self.click_width.value(),
            },
            rumble: RumbleParams {
                space: match self.rumble_space.value() {
                    RumbleSpace::Room => Space::Room,
                    RumbleSpace::Hall => Space::Hall,
                    RumbleSpace::Plate => Space::Plate,
                },
                send: self.rumble_send.value(),
                decay_s: self.rumble_decay_s.value(),
                drive: self.rumble_drive.value(),
                lowpass_hz: self.rumble_lowpass.value(),
                duck: self.rumble_duck.value(),
                release_s: self.rumble_release_ms.value() * 0.001,
            },
            mix: LayerMix {
                click: self.click_switches.layer(&self.click_level),
                body: self.body_switches.layer(&self.body_level),
                rumble: self.rumble_switches.layer(&self.rumble_level),
            },
            to_kick: ToKick {
                on: self.to_kick_on.value(),
                level: self.to_kick_level.value(),
                tilt_db: self.to_kick_tilt.value(),
                low_cut_hz: self.to_kick_low_cut.value(),
                width: self.to_kick_width.value(),
                per_layer: self.to_kick_mode.value() == ToKickMode::PerLayer,
                mute: self.synth_mute.value(),
                solo: self.synth_solo.value(),
            },
            synth_keyed: self.key_follow.value(),
            slots: {
                // The render thread may wait briefly while the editor loads a sample.
                let bank = self.samples.read().unwrap_or_else(|e| e.into_inner());
                std::array::from_fn(|i| SampleSlot {
                    sample: bank.slots[i].clone(),
                    settings: self.slots[i].settings(),
                })
            },
            auto_gain: self.auto_gain.value(),
        }
    }
}

pub(crate) fn signed(digits: usize) -> Arc<dyn Fn(f32) -> String + Send + Sync> {
    Arc::new(move |v| {
        let v = if v.abs() < 0.5 * 10f32.powi(-(digits as i32)) {
            0.0
        } else {
            v
        };
        format!("{v:+.digits$}")
    })
}

type StringToValue = Arc<dyn Fn(&str) -> Option<f32> + Send + Sync>;

pub(crate) fn strip_unit(unit: &'static str) -> StringToValue {
    Arc::new(move |s| {
        s.trim()
            .trim_end_matches(unit)
            .trim()
            .replace('\u{2212}', "-")
            .parse()
            .ok()
    })
}

/// A frequency that switches off at one end of its range ("Off" at or past `off`).
pub(crate) fn switchable_hz(
    name: &str,
    default: f32,
    min: f32,
    max: f32,
    off_at_min: bool,
) -> FloatParam {
    let off = if off_at_min { min } else { max };
    // Anything displayed as the off frequency is off, so text round-trips.
    let is_off = move |v: f32| {
        if off_at_min {
            v < off + 0.05
        } else {
            v > off - 0.05
        }
    };
    FloatParam::new(name, default, hz_range(min, max))
        .with_value_to_string(Arc::new(move |v| {
            if is_off(v) {
                "Off".to_string()
            } else {
                format!("{v:.1} Hz")
            }
        }))
        .with_string_to_value(Arc::new(move |s| {
            let s = s.trim();
            if s.eq_ignore_ascii_case("off") {
                Some(off)
            } else {
                s.trim_end_matches("Hz").trim().parse().ok()
            }
        }))
}

/// Stereo width 0–200 %, "Mono" at 0.
fn width(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 2.0 })
        .with_value_to_string(Arc::new(|v| {
            if v < 0.005 {
                "Mono".to_string()
            } else {
                format!("{:.0}%", v * 100.0)
            }
        }))
        .with_string_to_value(Arc::new(|s| {
            let s = s.trim();
            if s.eq_ignore_ascii_case("mono") {
                Some(0.0)
            } else {
                s.trim_end_matches('%')
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map(|v| v / 100.0)
            }
        }))
}

fn hz_range(min: f32, max: f32) -> FloatRange {
    FloatRange::Skewed {
        min,
        max,
        factor: FloatRange::skew_factor(-2.0),
    }
}

fn ms_range(min: f32, max: f32) -> FloatRange {
    FloatRange::Skewed {
        min,
        max,
        factor: FloatRange::skew_factor(-1.5),
    }
}

fn gain_range(min_db: f32, max_db: f32) -> FloatRange {
    FloatRange::Skewed {
        min: util::db_to_gain(min_db),
        max: util::db_to_gain(max_db),
        factor: FloatRange::gain_skew_factor(min_db, max_db),
    }
}

/// A pitch in hertz that also takes a typed note ("F1", "A#0 +20").
fn pitch(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, hz_range(min, max))
        .with_unit(" Hz")
        .with_value_to_string(formatters::v2s_f32_rounded(1))
        .with_string_to_value(Arc::new(tuning::parse))
}

pub(crate) fn hz(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, hz_range(min, max))
        .with_unit(" Hz")
        .with_value_to_string(formatters::v2s_f32_rounded(1))
}

pub(crate) fn ms(name: &str, default: f32, min: f32, max: f32, digits: usize) -> FloatParam {
    FloatParam::new(name, default, ms_range(min, max))
        .with_unit(" ms")
        .with_value_to_string(formatters::v2s_f32_rounded(digits))
}

pub(crate) fn percent(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_unit("%")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}

fn decibels(name: &str, default_db: f32, min_db: f32, max_db: f32) -> FloatParam {
    FloatParam::new(
        name,
        util::db_to_gain(default_db),
        gain_range(min_db, max_db),
    )
    .with_unit(" dB")
    .with_value_to_string(formatters::v2s_f32_gain_to_db(1))
    .with_string_to_value(formatters::s2v_f32_gain_to_db())
}

impl Default for KickSurgeonParams {
    fn default() -> Self {
        let d = BodyParams::default();
        let c = ClickParams::default();
        let r = RumbleParams::default();
        let mix = LayerMix::default();
        let k = ToKick::default();
        let db = kick_core::gain_to_db;
        Self {
            body_wave: EnumParam::new("Body Wave", BodyWave::Sine),
            start_hz: pitch("Start Pitch", d.start_hz, 40.0, 2000.0),
            end_hz: pitch("End Pitch", d.end_hz, 20.0, 200.0),
            tune_snap: BoolParam::new("Tune Snap", false),
            sweep_ms: FloatParam::new("Sweep", d.sweep_s * 1000.0, ms_range(1.0, 300.0))
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            curve: percent("Curve", d.curve),
            decay_ms: FloatParam::new("Decay", d.decay_s * 1000.0, ms_range(20.0, 2000.0))
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
            drive: percent("Drive", d.drive),
            body_level: decibels("Body Level", db(mix.body.level), -40.0, 6.0),
            body_switches: LayerSwitches::new("Body"),

            click_source: EnumParam::new("Click Source", ClickKind::Noise),
            click_tone: hz("Click Tone", c.tone_hz, 500.0, 12_000.0),
            click_decay_ms: ms("Click Decay", c.decay_s * 1000.0, 1.0, 100.0, 1),
            click_level: decibels("Click Level", db(mix.click.level), -40.0, 6.0),
            click_offset_ms: FloatParam::new(
                "Click Offset",
                c.offset_s * 1000.0,
                FloatRange::Linear {
                    min: -10.0,
                    max: 10.0,
                },
            )
            .with_unit(" ms")
            .with_value_to_string(Arc::new(|v| format!("{v:+.1}")))
            .with_string_to_value(Arc::new(|s| {
                s.trim().trim_end_matches("ms").trim().parse().ok()
            })),
            click_hp: hz("Click HP", c.hp_hz, 20.0, 5_000.0),
            click_width: percent("Click Width", c.width),
            click_switches: LayerSwitches::new("Click"),

            rumble_space: EnumParam::new("Rumble Space", RumbleSpace::Hall),
            rumble_send: percent("Rumble Send", r.send),
            rumble_decay_s: FloatParam::new(
                "Rumble Decay",
                r.decay_s,
                FloatRange::Skewed {
                    min: 0.2,
                    max: 6.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_unit(" s")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),
            rumble_drive: percent("Rumble Drive", r.drive),
            rumble_lowpass: hz("Rumble Low-pass", r.lowpass_hz, 40.0, 1_000.0),
            rumble_duck: percent("Rumble Duck", r.duck),
            rumble_release_ms: ms("Rumble Release", r.release_s * 1000.0, 10.0, 1000.0, 0),
            rumble_level: decibels("Rumble Level", db(mix.rumble.level), -40.0, 6.0),
            rumble_switches: LayerSwitches::new("Rumble"),

            to_kick_on: BoolParam::new("To Kick On", true),
            to_kick_mode: EnumParam::new("To Kick Mode", ToKickMode::OneLayer),
            to_kick_level: decibels("To Kick Level", db(k.level), -40.0, 6.0),
            to_kick_tilt: FloatParam::new(
                "To Kick Tilt",
                k.tilt_db,
                FloatRange::Linear {
                    min: -6.0,
                    max: 6.0,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(Arc::new(|v| format!("{v:+.1}")))
            .with_string_to_value(Arc::new(|s| {
                s.trim().trim_end_matches("dB").trim().parse().ok()
            })),
            to_kick_low_cut: switchable_hz(
                "To Kick Low Cut",
                k.low_cut_hz,
                LOW_CUT_OFF_HZ,
                300.0,
                true,
            ),
            to_kick_width: width("To Kick Width", k.width),
            synth_mute: BoolParam::new("Synth Mute", false),
            synth_solo: BoolParam::new("Synth Solo", false),
            synth_lock: BoolParam::new("Synth Lock", false),

            slots: std::array::from_fn(|i| SlotParams::new(i + 1)),
            auto_gain: BoolParam::new("Auto Gain", true),
            samples: Arc::new(RwLock::new(SampleBank::default())),

            fx: FxParams::default(),
            key_follow: BoolParam::new("Key Follow", false),
            velocity_sens: percent("Velocity", 0.5),
            output_gain: decibels("Output", -3.0, -30.0, 6.0)
                .with_smoother(SmoothingStyle::Logarithmic(20.0)),

            editor_state: editor::default_state(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// value -> text -> value -> text gives the same text, across each parameter's range.
    #[test]
    fn text_round_trips() {
        let params = KickSurgeonParams::default();
        for (id, ptr, _) in params.param_map() {
            for i in 0..=200 {
                let normalized = i as f32 / 200.0;
                // SAFETY: the pointer comes from `params`, which outlives this loop.
                let (text, back) = unsafe {
                    let text = ptr.normalized_value_to_string(normalized, true);
                    let back = ptr.string_to_normalized_value(&text);
                    (text, back)
                };
                let back = back.unwrap_or_else(|| panic!("{id}: cannot parse '{text}'"));
                let again = unsafe { ptr.normalized_value_to_string(back, true) };
                assert_eq!(text, again, "{id} at {normalized}");
            }
        }
    }

    /// What a host saves and restores: samples come back with their slot settings.
    #[test]
    fn samples_survive_a_state_round_trip() {
        let params = KickSurgeonParams::default();
        let x: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.02).sin() * 0.7).collect();
        let y: Vec<f32> = x.iter().map(|v| -v).collect();
        params.samples.write().unwrap().slots[3] =
            Some(kick_core::Sample::new("punch.wav", 44_100.0, x, y).into());
        let saved = params.serialize_fields();

        let restored = KickSurgeonParams::default();
        restored.deserialize_fields(&saved);
        let a = params.patch();
        let b = restored.patch();
        assert_eq!(restored.samples.read().unwrap().used(), 1);
        let (sa, sb) = (
            a.slots[3].sample.as_ref().unwrap(),
            b.slots[3].sample.as_ref().unwrap(),
        );
        assert_eq!(**sa, **sb);
        assert_eq!(
            kick_core::render_kick(&a, 48_000.0),
            kick_core::render_kick(&b, 48_000.0)
        );
    }

    #[test]
    fn defaults_build_the_engine_defaults() {
        let patch = KickSurgeonParams::default().patch();
        let expected = KickPatch::default();
        // Compare to 4 decimals: ms -> s conversions are not exact in f32.
        let same = |a: &dyn std::fmt::Debug, b: &dyn std::fmt::Debug| {
            assert_eq!(format!("{a:.4?}"), format!("{b:.4?}"));
        };
        same(&patch.body, &expected.body);
        same(&patch.click, &expected.click);
        same(&patch.rumble, &expected.rumble);
        same(&patch.to_kick, &expected.to_kick);
        let (a, b) = (patch.synth_gains(), expected.synth_gains());
        for (x, y) in [(a.0, b.0), (a.1, b.1), (a.2, b.2)] {
            assert!((x - y).abs() < 1e-3, "{x} vs {y}");
        }
    }
}
