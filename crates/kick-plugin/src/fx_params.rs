//! FX tab parameters: the chain order, and each module's switch and four knobs.
//!
//! These are playback parameters: the audio thread runs the chain after the voice, so a
//! change is heard at once (the render thread only uses them for the Output view).

use kick_core::fx::{
    ClipFx, DriveFx, EqFx, FilterFx, GlueFx, LimitFx, TransientFx, FX_HIGH_CUT_OFF_HZ,
    FX_LOW_CUT_OFF_HZ, LIMIT_MAX_LOOKAHEAD_S,
};
use kick_core::{FxSettings, Module, CHAIN_LEN};
use nih_plug::prelude::*;
use std::sync::Arc;

use crate::params::{hz, ms, percent, signed, strip_unit, switchable_hz};

/// What sits at one place of the chain.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxSlot {
    Empty,
    Drive,
    #[name = "EQ"]
    Eq,
    Transient,
    Filter,
    Glue,
    Clipper,
    Limiter,
}

impl FxSlot {
    pub fn module(self) -> Option<Module> {
        match self {
            FxSlot::Empty => None,
            FxSlot::Drive => Some(Module::Drive),
            FxSlot::Eq => Some(Module::Eq),
            FxSlot::Transient => Some(Module::Transient),
            FxSlot::Filter => Some(Module::Filter),
            FxSlot::Glue => Some(Module::Glue),
            FxSlot::Clipper => Some(Module::Clipper),
            FxSlot::Limiter => Some(Module::Limiter),
        }
    }

    pub fn from_module(m: Option<Module>) -> Self {
        match m {
            None => FxSlot::Empty,
            Some(Module::Drive) => FxSlot::Drive,
            Some(Module::Eq) => FxSlot::Eq,
            Some(Module::Transient) => FxSlot::Transient,
            Some(Module::Filter) => FxSlot::Filter,
            Some(Module::Glue) => FxSlot::Glue,
            Some(Module::Clipper) => FxSlot::Clipper,
            Some(Module::Limiter) => FxSlot::Limiter,
        }
    }
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slope {
    #[name = "12 dB"]
    Gentle,
    #[name = "24 dB"]
    Steep,
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oversample {
    #[name = "1x"]
    X1,
    #[name = "2x"]
    X2,
    #[name = "4x"]
    X4,
    #[name = "8x"]
    X8,
}

impl Oversample {
    pub fn factor(self) -> u8 {
        match self {
            Oversample::X1 => 1,
            Oversample::X2 => 2,
            Oversample::X4 => 4,
            Oversample::X8 => 8,
        }
    }

    pub fn from_factor(f: u8) -> Self {
        match f {
            0 | 1 => Oversample::X1,
            2 => Oversample::X2,
            3 | 4 => Oversample::X4,
            _ => Oversample::X8,
        }
    }

    /// The next factor, wrapping from 8x to 1x (the Drive card's chip).
    pub fn next(self) -> Self {
        Self::from_factor(self.factor() * 2 % 16)
    }
}

/// One oversampling factor for every module that distorts (Drive and Clipper), or each its own.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxQuality {
    #[name = "Per module"]
    PerModule,
    #[name = "1x"]
    X1,
    #[name = "2x"]
    X2,
    #[name = "4x"]
    X4,
    #[name = "8x"]
    X8,
}

impl FxQuality {
    /// The factor that replaces the modules' own, if any.
    pub fn factor(self) -> Option<u8> {
        match self {
            FxQuality::PerModule => None,
            FxQuality::X1 => Some(1),
            FxQuality::X2 => Some(2),
            FxQuality::X4 => Some(4),
            FxQuality::X8 => Some(8),
        }
    }

    /// Per module, 1x, 2x, 4x, 8x, Per module... (the chain bar's chip).
    pub fn next(self) -> Self {
        match self {
            FxQuality::PerModule => FxQuality::X1,
            FxQuality::X1 => FxQuality::X2,
            FxQuality::X2 => FxQuality::X4,
            FxQuality::X4 => FxQuality::X8,
            FxQuality::X8 => FxQuality::PerModule,
        }
    }
}

#[derive(Params)]
pub struct FxParams {
    /// The whole chain: off is the output view's "Before".
    #[id = "fx_on"]
    pub on: BoolParam,
    /// Oversampling for all distorting modules at once (or Per module).
    #[id = "fx_os_all"]
    pub quality: EnumParam<FxQuality>,
    /// What runs at each place of the chain, in order. IDs `fx_order_1` to `fx_order_7`.
    #[id = "fx_order_1"]
    pub order_1: EnumParam<FxSlot>,
    #[id = "fx_order_2"]
    pub order_2: EnumParam<FxSlot>,
    #[id = "fx_order_3"]
    pub order_3: EnumParam<FxSlot>,
    #[id = "fx_order_4"]
    pub order_4: EnumParam<FxSlot>,
    #[id = "fx_order_5"]
    pub order_5: EnumParam<FxSlot>,
    #[id = "fx_order_6"]
    pub order_6: EnumParam<FxSlot>,
    #[id = "fx_order_7"]
    pub order_7: EnumParam<FxSlot>,

    #[id = "fx_drive_on"]
    pub drive_on: BoolParam,
    #[id = "fx_drive"]
    pub drive: FloatParam,
    #[id = "fx_drive_tone"]
    pub drive_tone: FloatParam,
    #[id = "fx_drive_mix"]
    pub drive_mix: FloatParam,
    #[id = "fx_drive_out"]
    pub drive_out: FloatParam,
    #[id = "fx_drive_os"]
    pub drive_oversample: EnumParam<Oversample>,

    #[id = "fx_eq_on"]
    pub eq_on: BoolParam,
    #[id = "fx_eq_low"]
    pub eq_low: FloatParam,
    #[id = "fx_eq_mid"]
    pub eq_mid: FloatParam,
    #[id = "fx_eq_freq"]
    pub eq_freq: FloatParam,
    #[id = "fx_eq_high"]
    pub eq_high: FloatParam,

    #[id = "fx_tr_on"]
    pub tr_on: BoolParam,
    #[id = "fx_tr_attack"]
    pub tr_attack: FloatParam,
    #[id = "fx_tr_sustain"]
    pub tr_sustain: FloatParam,
    #[id = "fx_tr_speed"]
    pub tr_speed: FloatParam,
    #[id = "fx_tr_mix"]
    pub tr_mix: FloatParam,

    #[id = "fx_filter_on"]
    pub filter_on: BoolParam,
    #[id = "fx_filter_low"]
    pub filter_low: FloatParam,
    #[id = "fx_filter_slope"]
    pub filter_slope: EnumParam<Slope>,
    #[id = "fx_filter_high"]
    pub filter_high: FloatParam,
    #[id = "fx_filter_res"]
    pub filter_res: FloatParam,

    #[id = "fx_glue_on"]
    pub glue_on: BoolParam,
    #[id = "fx_glue_thresh"]
    pub glue_threshold: FloatParam,
    #[id = "fx_glue_ratio"]
    pub glue_ratio: FloatParam,
    #[id = "fx_glue_attack"]
    pub glue_attack: FloatParam,
    #[id = "fx_glue_release"]
    pub glue_release: FloatParam,

    #[id = "fx_clip_on"]
    pub clip_on: BoolParam,
    #[id = "fx_clip_ceiling"]
    pub clip_ceiling: FloatParam,
    #[id = "fx_clip_knee"]
    pub clip_knee: FloatParam,
    #[id = "fx_clip_os"]
    pub clip_oversample: EnumParam<Oversample>,
    #[id = "fx_clip_gain"]
    pub clip_gain: FloatParam,

    #[id = "fx_lim_on"]
    pub lim_on: BoolParam,
    #[id = "fx_lim_gain"]
    pub lim_gain: FloatParam,
    #[id = "fx_lim_ceiling"]
    pub lim_ceiling: FloatParam,
    #[id = "fx_lim_lookahead"]
    pub lim_lookahead: FloatParam,
    #[id = "fx_lim_release"]
    pub lim_release: FloatParam,
}

/// A level in dB on a linear range, shown signed ("+3.0 dB").
fn db(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max })
        .with_unit(" dB")
        .with_value_to_string(signed(1))
        .with_string_to_value(strip_unit("dB"))
}

impl Default for FxParams {
    fn default() -> Self {
        let d = FxSettings::default();
        let order = |i: usize| {
            EnumParam::new(
                format!("FX Place {}", i + 1),
                FxSlot::from_module(d.order[i]),
            )
        };
        Self {
            on: BoolParam::new("FX", d.on),
            quality: EnumParam::new("FX Oversampling", FxQuality::PerModule),
            order_1: order(0),
            order_2: order(1),
            order_3: order(2),
            order_4: order(3),
            order_5: order(4),
            order_6: order(5),
            order_7: order(6),

            drive_on: BoolParam::new("FX Drive On", d.drive.on),
            drive: percent("FX Drive", d.drive.drive),
            drive_tone: hz("FX Drive Tone", d.drive.tone_hz, 200.0, 20_000.0),
            drive_mix: percent("FX Drive Mix", d.drive.mix),
            drive_out: db("FX Drive Out", d.drive.out_db, -12.0, 12.0),
            drive_oversample: EnumParam::new(
                "FX Drive Oversample",
                Oversample::from_factor(d.drive.oversample),
            ),

            eq_on: BoolParam::new("FX EQ On", d.eq.on),
            eq_low: db("FX EQ Low", d.eq.low_db, -12.0, 12.0),
            eq_mid: db("FX EQ Low-mid", d.eq.mid_db, -12.0, 12.0),
            eq_freq: hz("FX EQ Freq", d.eq.mid_hz, 100.0, 2_000.0),
            eq_high: db("FX EQ High", d.eq.high_db, -12.0, 12.0),

            tr_on: BoolParam::new("FX Transient On", d.transient.on),
            tr_attack: db("FX Transient Attack", d.transient.attack_db, -12.0, 12.0),
            tr_sustain: db("FX Transient Sustain", d.transient.sustain_db, -12.0, 12.0),
            tr_speed: ms(
                "FX Transient Speed",
                d.transient.speed_s * 1000.0,
                1.0,
                50.0,
                1,
            ),
            tr_mix: percent("FX Transient Mix", d.transient.mix),

            filter_on: BoolParam::new("FX Filter On", d.filter.on),
            filter_low: switchable_hz(
                "FX Low Cut",
                d.filter.low_cut_hz,
                FX_LOW_CUT_OFF_HZ,
                500.0,
                true,
            ),
            filter_slope: EnumParam::new(
                "FX Filter Slope",
                if d.filter.steep {
                    Slope::Steep
                } else {
                    Slope::Gentle
                },
            ),
            filter_high: switchable_hz(
                "FX High Cut",
                d.filter.high_cut_hz,
                1_000.0,
                FX_HIGH_CUT_OFF_HZ,
                false,
            ),
            filter_res: FloatParam::new(
                "FX Filter Res",
                d.filter.res,
                FloatRange::Skewed {
                    min: 0.5,
                    max: 4.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            glue_on: BoolParam::new("FX Glue On", d.glue.on),
            glue_threshold: db("FX Glue Threshold", d.glue.threshold_db, -40.0, 0.0),
            glue_ratio: FloatParam::new(
                "FX Glue Ratio",
                d.glue.ratio,
                FloatRange::Skewed {
                    min: 1.0,
                    max: 20.0,
                    factor: FloatRange::skew_factor(-1.5),
                },
            )
            .with_value_to_string(Arc::new(|v| format!("{v:.1}:1")))
            .with_string_to_value(strip_unit(":1")),
            glue_attack: ms("FX Glue Attack", d.glue.attack_s * 1000.0, 0.1, 100.0, 1),
            glue_release: ms(
                "FX Glue Release",
                d.glue.release_s * 1000.0,
                10.0,
                1000.0,
                0,
            ),

            clip_on: BoolParam::new("FX Clipper On", d.clip.on),
            clip_ceiling: db("FX Clip Ceiling", d.clip.ceiling_db, -12.0, 0.0),
            clip_knee: percent("FX Clip Knee", d.clip.knee),
            clip_oversample: EnumParam::new(
                "FX Clip Oversample",
                Oversample::from_factor(d.clip.oversample),
            ),
            clip_gain: db("FX Clip Gain", d.clip.gain_db, 0.0, 24.0),

            lim_on: BoolParam::new("FX Limiter On", d.limit.on),
            lim_gain: db("FX Limiter Gain", d.limit.gain_db, 0.0, 24.0),
            lim_ceiling: db("FX Limiter Ceiling", d.limit.ceiling_db, -12.0, 0.0),
            lim_lookahead: FloatParam::new(
                "FX Limiter Lookahead",
                d.limit.lookahead_s * 1000.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: LIMIT_MAX_LOOKAHEAD_S * 1000.0,
                },
            )
            .with_unit(" ms")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),
            lim_release: ms(
                "FX Limiter Release",
                d.limit.release_s * 1000.0,
                5.0,
                500.0,
                0,
            ),
        }
    }
}

impl FxParams {
    pub fn order_param(&self, place: usize) -> &EnumParam<FxSlot> {
        match place {
            0 => &self.order_1,
            1 => &self.order_2,
            2 => &self.order_3,
            3 => &self.order_4,
            4 => &self.order_5,
            5 => &self.order_6,
            _ => &self.order_7,
        }
    }

    /// The chain order. A module set at two places runs only at the first.
    pub fn order(&self) -> [Option<Module>; CHAIN_LEN] {
        first_places(std::array::from_fn(|i| {
            self.order_param(i).value().module()
        }))
    }

    pub fn module_on(&self, m: Module) -> &BoolParam {
        match m {
            Module::Drive => &self.drive_on,
            Module::Eq => &self.eq_on,
            Module::Transient => &self.tr_on,
            Module::Filter => &self.filter_on,
            Module::Glue => &self.glue_on,
            Module::Clipper => &self.clip_on,
            Module::Limiter => &self.lim_on,
        }
    }

    /// The Drive module's oversampling: the chain's if set, else its own.
    pub fn drive_factor(&self) -> u8 {
        self.quality
            .value()
            .factor()
            .unwrap_or(self.drive_oversample.value().factor())
    }

    /// The Clipper's oversampling: the chain's if set, else its own.
    pub fn clip_factor(&self) -> u8 {
        self.quality
            .value()
            .factor()
            .unwrap_or(self.clip_oversample.value().factor())
    }

    /// The current settings. Plain values only: safe on the audio thread.
    pub fn settings(&self) -> FxSettings {
        FxSettings {
            on: self.on.value(),
            order: self.order(),
            drive: DriveFx {
                on: self.drive_on.value(),
                drive: self.drive.value(),
                tone_hz: self.drive_tone.value(),
                mix: self.drive_mix.value(),
                out_db: self.drive_out.value(),
                oversample: self.drive_factor(),
            },
            eq: EqFx {
                on: self.eq_on.value(),
                low_db: self.eq_low.value(),
                mid_db: self.eq_mid.value(),
                mid_hz: self.eq_freq.value(),
                high_db: self.eq_high.value(),
            },
            transient: TransientFx {
                on: self.tr_on.value(),
                attack_db: self.tr_attack.value(),
                sustain_db: self.tr_sustain.value(),
                speed_s: self.tr_speed.value() * 0.001,
                mix: self.tr_mix.value(),
            },
            filter: FilterFx {
                on: self.filter_on.value(),
                low_cut_hz: self.filter_low.value(),
                steep: self.filter_slope.value() == Slope::Steep,
                high_cut_hz: self.filter_high.value(),
                res: self.filter_res.value(),
            },
            glue: GlueFx {
                on: self.glue_on.value(),
                threshold_db: self.glue_threshold.value(),
                ratio: self.glue_ratio.value(),
                attack_s: self.glue_attack.value() * 0.001,
                release_s: self.glue_release.value() * 0.001,
            },
            clip: ClipFx {
                on: self.clip_on.value(),
                ceiling_db: self.clip_ceiling.value(),
                knee: self.clip_knee.value(),
                oversample: self.clip_factor(),
                gain_db: self.clip_gain.value(),
            },
            limit: LimitFx {
                on: self.lim_on.value(),
                gain_db: self.lim_gain.value(),
                ceiling_db: self.lim_ceiling.value(),
                lookahead_s: self.lim_lookahead.value() * 0.001,
                release_s: self.lim_release.value() * 0.001,
            },
        }
    }
}

/// Keeps each module at its first place only.
fn first_places(order: [Option<Module>; CHAIN_LEN]) -> [Option<Module>; CHAIN_LEN] {
    let mut seen = [false; Module::ALL.len()];
    order.map(|m| {
        let m = m?;
        (!std::mem::replace(&mut seen[m.index()], true)).then_some(m)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_engine() {
        let a = FxParams::default().settings();
        let b = FxSettings::default();
        assert_eq!(format!("{a:.4?}"), format!("{b:.4?}"));
    }

    #[test]
    fn a_module_runs_once() {
        let d = Some(Module::Drive);
        let order = first_places([d, None, d, Some(Module::Eq), None, None, d]);
        assert_eq!(order, [d, None, None, Some(Module::Eq), None, None, None]);
    }

    #[test]
    fn chain_oversampling_overrides_the_modules() {
        let p = FxParams::default();
        let own = (p.drive_factor(), p.clip_factor());
        assert_eq!(
            own,
            (
                p.drive_oversample.value().factor(),
                p.clip_oversample.value().factor()
            )
        );
        let mut q = FxQuality::PerModule;
        let mut seen = vec![q.factor()];
        for _ in 0..5 {
            q = q.next();
            seen.push(q.factor());
        }
        assert_eq!(seen, [None, Some(1), Some(2), Some(4), Some(8), None]);
    }

    #[test]
    fn oversample_chip_cycles() {
        let mut o = Oversample::X1;
        let mut seen = vec![];
        for _ in 0..4 {
            o = o.next();
            seen.push(o.factor());
        }
        assert_eq!(seen, [2, 4, 8, 1]);
    }
}
