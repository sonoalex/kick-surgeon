//! Kick Surgeon sound engine.
//!
//! Architecture: the kick is rendered to a stereo buffer ([`render_kick_into`]) off the
//! audio thread, then played back by a [`KickVoice`].
//!
//! Synth layers (Synth tab):
//! - [`body`]: oscillator with a pitch drop, decay and drive;
//! - [`click`]: noise burst or sine blip on top;
//! - [`rumble`]: the body through a reverb, drive, low-pass and ducking.
//!
//! Sample layers (Kick tab): [`sampler`], 12 slots of [`sample`]s on a timeline.
//!
//! Rules for everything in this crate:
//! - [`KickVoice`] never allocates after construction (it runs on the audio thread);
//! - deterministic output for the same parameters;
//! - no plugin or GUI dependencies, so it can be tested and rendered offline.

pub mod analysis;
pub mod body;
pub mod click;
pub mod dsp;
pub mod fit;
pub mod fx;
mod render;
pub mod rumble;
pub mod sample;
pub mod sampler;
mod voice;

pub use body::{BodyParams, Wave};
pub use click::{ClickParams, ClickSource};
pub use dsp::{db_to_gain, drive, gain_to_db};
pub use fit::{clone_kick, Cloned};
pub use fx::{apply_fx, apply_fx_aligned, loudness_lufs, FxChain, FxSettings, Module, CHAIN_LEN};
pub use render::{
    render_kick, render_kick_layers, render_kick_parts, render_synth_bounce, Kick, KickParts,
    KickPatch, Layer, LayerMix, LayerRenders, Parts, StereoKick, ToKick, AUTO_GAIN_TARGET_DB,
    END_FADE_SECONDS, LOW_CUT_OFF_HZ, MAX_KICK_SECONDS, MIN_KICK_SECONDS,
};
pub use rumble::{RumbleParams, Space};
pub use sample::{load_sample, Sample, SampleRef};
pub use sampler::{FadeCurve, SampleSlot, SlotSettings, SLOTS};
pub use voice::{key_follow_rate, KickVoice, DECLICK_SECONDS};
