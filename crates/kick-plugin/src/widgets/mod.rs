//! Custom widgets for the Kick Surgeon editor.

pub mod bpm;
pub mod draw;
pub mod fader;
pub mod fx_views;
pub mod kick_view;
pub mod knob;
pub mod lane;
pub mod logo;
pub mod meter;
pub mod theme;
pub mod waveform;

pub use bpm::BpmField;
pub use fader::Fader;
pub use kick_view::{KickView, Show};
pub use knob::Knob;
pub use lane::Lane;
pub use logo::Logo;
pub use meter::Meter;
pub use waveform::Waveform;
