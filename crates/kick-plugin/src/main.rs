//! Standalone Kick Surgeon app: opens the editor and plays through the default audio
//! output, no DAW needed. Run `kick-surgeon --help` for audio/MIDI device options.

use kick_plugin::KickSurgeon;
use nih_plug::prelude::*;

fn main() {
    nih_export_standalone::<KickSurgeon>();
}
