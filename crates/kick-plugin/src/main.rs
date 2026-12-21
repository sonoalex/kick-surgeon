//! Standalone Kickforge app: opens the editor and plays through the default audio
//! output, no DAW needed. Run `kickforge --help` for audio/MIDI device options.

use kick_plugin::Kickforge;
use nih_plug::prelude::*;

fn main() {
    nih_export_standalone::<Kickforge>();
}
