//! Standalone Kick Surgeon app: opens the editor and plays through the default audio
//! output, no DAW needed. Run `kick-surgeon --help` for audio/MIDI device options.

// A release build on Windows opens no console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use kick_plugin::KickSurgeon;
use nih_plug::prelude::*;

fn main() {
    nih_export_standalone::<KickSurgeon>();
}
