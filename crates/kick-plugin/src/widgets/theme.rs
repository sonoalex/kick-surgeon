//! Colours from the UI mockup (dark theme), shared by widgets and layout.
//! Keep in sync with `editor.css`.

use nih_plug_vizia::vizia::prelude::Color;
use nih_plug_vizia::vizia::vg;

pub type Rgb = (u8, u8, u8);

/// Inactive chips, fader tracks inside panels.
pub const RAISED: Rgb = (0x28, 0x28, 0x2c);
/// Knob tracks and grid lines.
pub const TRACK: Rgb = (0x30, 0x30, 0x35);
/// Knob centre.
pub const KNOB_CAP: Rgb = (0x3a, 0x3a, 0x40);
/// Rules and the waveform centre line.
pub const RULE: Rgb = (0x55, 0x55, 0x5c);
/// Main text, selected chips, fader thumbs.
pub const TEXT: Rgb = (0xed, 0xed, 0xed);
/// Secondary text.
pub const TEXT_SOFT: Rgb = (0xa3, 0xa3, 0xa8);

pub const BLUE: Rgb = (0x39, 0x5f, 0xff);
pub const PURPLE: Rgb = (0x9d, 0x3a, 0xbb);
pub const PINK: Rgb = (0xff, 0x45, 0x6d);
pub const YELLOW: Rgb = (0xf9, 0xc4, 0x33);
pub const GREEN: Rgb = (0x2e, 0xe7, 0x8d);
pub const CYAN: Rgb = (0x1f, 0xcf, 0xed);
pub const ORANGE: Rgb = (0xff, 0x8a, 0x3d);

pub fn css((r, g, b): Rgb) -> Color {
    Color::rgb(r, g, b)
}

pub fn vg((r, g, b): Rgb) -> vg::Color {
    vg::Color::rgb(r, g, b)
}

pub fn vga((r, g, b): Rgb, alpha: u8) -> vg::Color {
    vg::Color::rgba(r, g, b, alpha)
}
