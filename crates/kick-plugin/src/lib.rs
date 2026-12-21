//! Kickforge plugin: wraps `kick-core` as a CLAP and VST3 instrument.
//!
//! Render, then play: a render thread turns the parameters into a kick buffer
//! ([`render_thread`]); the audio thread only plays that buffer with a [`KickVoice`], picking
//! up the newest render at each hit. MIDI note-on, or the editor's Hit / Loop buttons,
//! trigger a hit. The FX chain runs after the voice, on the audio thread; it is reset when a
//! hit starts from silence, so each hit sounds exactly like the export.

// Triggered inside nih-plug's `nih_export_vst3!` expansion (vst3-com vtables), not our code.
#![allow(semicolon_in_expressions_from_non_local_macros)]

use kick_core::{key_follow_rate, FxChain, FxSettings, KickVoice, SampleRef};
use nih_plug::prelude::*;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use triple_buffer::Output;

mod dragout;
mod editor;
mod export;
mod fx_params;
mod latency;
mod library;
mod params;
mod presets;
mod render_thread;
mod samples;
mod widgets;

pub use params::KickforgeParams;
use render_thread::{KickBuffer, RenderStats, RenderThread};

/// How long the FX chain runs on after a hit ends.
const FX_TAIL_SECONDS: f32 = 0.5;

/// Tempo of the editor's preview loop.
pub const LOOP_BPM: f32 = 128.0;

pub struct Kickforge {
    params: Arc<KickforgeParams>,
    shared: Arc<Shared>,
    voice: KickVoice,
    fx: FxChain,
    /// Pads the FX chain's latency up to the constant one reported to the host.
    pad: latency::LatencyPad,
    /// Samples the FX chain has run since the voice went quiet (for its tail).
    fx_quiet: usize,
    /// Reading end of the render thread's triple buffer. `None` until initialised.
    kick: Option<Output<KickBuffer>>,
    render_thread: Option<RenderThread>,
    /// Samples until the next preview-loop hit.
    loop_countdown: usize,
    was_looping: bool,
    sample_rate: f32,
    /// Per-sample decay factor of the output meter.
    meter_decay: f32,
    preview: Preview,
}

/// Level of the library preview.
const PREVIEW_GAIN: f32 = 0.7;

/// State shared between the editor (GUI thread) and the audio thread. Lock-free on the
/// audio side (the preview slot is only ever `try_lock`ed there).
#[derive(Default)]
pub struct Shared {
    /// Set by the editor's Hit button; the audio thread triggers a kick and clears it.
    pub hit: AtomicBool,
    /// Preview loop: a kick on every beat at [`LOOP_BPM`].
    pub looping: AtomicBool,
    /// Output peak (linear gain, as f32 bits) for the meter.
    peak_bits: AtomicU32,
    pub render_stats: Arc<RenderStats>,
    /// Library preview: the editor puts a sample here (or `None` to stop) and sets
    /// `preview_go`. The audio thread swaps it with the one it was playing, so the old one is
    /// freed later by the editor, never on the audio thread.
    pub preview: Mutex<Option<SampleRef>>,
    pub preview_go: AtomicBool,
    /// The session's sample rate (f32 bits; 0 before `initialize`), for exports.
    sample_rate_bits: AtomicU32,
}

impl Shared {
    /// Plays `sample` once (outside the FX chain), or stops the preview with `None`.
    pub fn set_preview(&self, sample: Option<SampleRef>) {
        let mut slot = self.preview.lock().unwrap_or_else(|e| e.into_inner());
        *slot = sample;
        self.preview_go.store(true, Ordering::Release);
    }
}

/// The library preview being played on the audio thread.
struct Preview {
    sample: Option<SampleRef>,
    /// Position in the sample's own samples.
    pos: f64,
}

impl Preview {
    /// Next stereo sample at `step` (sample rate ratio), linear interpolation.
    #[inline]
    fn next(&mut self, step: f64) -> (f32, f32) {
        let Some(s) = &self.sample else {
            return (0.0, 0.0);
        };
        let i = self.pos as usize;
        if i + 1 >= s.len() {
            return (0.0, 0.0);
        }
        let f = (self.pos - i as f64) as f32;
        let lerp = |x: &[f32]| x[i] + (x[i + 1] - x[i]) * f;
        self.pos += step;
        (lerp(&s.left), lerp(&s.right))
    }
}

impl Shared {
    /// The session's sample rate, or 0 before the plugin is initialised.
    pub fn sample_rate(&self) -> f32 {
        f32::from_bits(self.sample_rate_bits.load(Ordering::Relaxed))
    }

    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.load(Ordering::Relaxed))
    }
    fn set_peak(&self, v: f32) {
        self.peak_bits.store(v.to_bits(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn preview_plays_once_at_the_session_rate() {
        let x: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let s: SampleRef = kick_core::Sample::new("t", 24_000.0, x.clone(), x).into();
        let mut p = Preview {
            sample: Some(s),
            pos: 0.0,
        };
        // A 24 kHz sample at 48 kHz: half steps, linearly interpolated.
        let out: Vec<f32> = (0..4).map(|_| p.next(0.5).0).collect();
        assert_eq!(out, [0.0, 0.5, 1.0, 1.5]);
        // Ends in silence, and stays there.
        let rest: Vec<f32> = (0..300).map(|_| p.next(0.5).0).collect();
        assert!(rest[200..].iter().all(|&v| v == 0.0));
    }

    #[test]
    fn preview_swap_hands_the_old_sample_back() {
        let shared = Shared::default();
        let a: SampleRef = kick_core::Sample::new("a", 48_000.0, vec![0.0; 8], vec![0.0; 8]).into();
        shared.set_preview(Some(a.clone()));
        let mut playing: Option<SampleRef> = None;
        assert!(shared.preview_go.swap(false, Ordering::Acquire));
        std::mem::swap(&mut *shared.preview.lock().unwrap(), &mut playing);
        assert_eq!(playing.as_ref(), Some(&a));
        // The editor's slot is empty now; the next set replaces nothing the audio side owns.
        assert!(shared.preview.lock().unwrap().is_none());
    }
}

impl Default for Kickforge {
    fn default() -> Self {
        Self {
            params: Arc::new(KickforgeParams::default()),
            shared: Arc::new(Shared::default()),
            voice: KickVoice::new(44_100.0),
            fx: FxChain::new(44_100.0),
            pad: latency::LatencyPad::new(0),
            fx_quiet: usize::MAX,
            kick: None,
            render_thread: None,
            loop_countdown: 0,
            was_looping: false,
            sample_rate: 44_100.0,
            meter_decay: 0.0,
            preview: Preview {
                sample: None,
                pos: 0.0,
            },
        }
    }
}

impl Kickforge {
    /// Starts a hit: fades out the sounding one, switches to the newest render, plays it.
    /// `note` is the MIDI note for key follow; `None` plays at the rendered pitch.
    fn trigger(&mut self, note: Option<u8>, velocity: f32) {
        let Some(kick) = self.kick.as_mut() else {
            return;
        };
        if !self.voice.is_active() {
            // From silence: start the chain clean, as the export does.
            self.fx.reset();
        }
        self.fx_quiet = 0;
        self.voice.capture_tail(kick.peek_output_buffer().parts());
        let buffer = kick.read();

        // The rate applies to the keyed layers only; with none keyed it changes nothing.
        let rate = match note {
            Some(note) => key_follow_rate(note, buffer.root_hz),
            None => 1.0,
        };
        let sens = self.params.velocity_sens.value();
        self.voice.start(rate, 1.0 - sens + sens * velocity);
    }
}

impl Plugin for Kickforge {
    const NAME: &'static str = "Kickforge";
    const VENDOR: &'static str = "Kickforge";
    const URL: &'static str = "https://github.com/kickforge/kickforge";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(
            self.params.clone(),
            self.shared.clone(),
            self.params.editor_state.clone(),
        )
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        let sample_rate = buffer_config.sample_rate;

        // The buffers are sized for this sample rate, so (re)start the render thread when it
        // changes. Joining the old thread takes at most one poll interval.
        if self.render_thread.is_none() || sample_rate != self.sample_rate {
            self.render_thread = None;
            self.kick = None;
            let params = self.params.clone();
            let (thread, output) = RenderThread::start(
                move || (params.patch(), params.fx.settings()),
                self.shared.render_stats.clone(),
                sample_rate,
            );
            self.render_thread = Some(thread);
            self.kick = Some(output);
        }

        self.sample_rate = sample_rate;
        self.shared
            .sample_rate_bits
            .store(sample_rate.to_bits(), Ordering::Relaxed);
        self.voice.set_sample_rate(sample_rate);
        // Fixed-size state only: no allocation after this.
        self.fx = FxChain::new(sample_rate);
        self.fx.configure(&self.params.fx.settings());
        self.pad = latency::LatencyPad::new(FxSettings::max_latency_samples(sample_rate));
        self.pad.configure(&self.params.fx.settings(), sample_rate);
        context.set_latency_samples(self.pad.total() as u32);
        // Meter falls 20 dB in about 300 ms.
        self.meter_decay = 0.1f32.powf(1.0 / (0.3 * sample_rate));
        true
    }

    fn reset(&mut self) {
        self.voice.reset();
        self.fx.reset();
        self.pad.reset();
        self.fx_quiet = usize::MAX;
        self.loop_countdown = 0;
        self.shared.set_peak(0.0);
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let mut next_event = context.next_event();

        // FX changes apply from this block on.
        let fx = self.params.fx.settings();
        if fx != *self.fx.settings() {
            self.fx.configure(&fx);
            self.pad.configure(&fx, self.sample_rate);
        }
        // How long the chain keeps running after the voice ends (filter and Glue tails).
        let fx_tail = (FX_TAIL_SECONDS * self.sample_rate) as usize;

        if self.shared.hit.swap(false, Ordering::Relaxed) {
            self.trigger(None, 1.0);
        }
        let looping = self.shared.looping.load(Ordering::Relaxed);
        if looping && !self.was_looping {
            self.loop_countdown = 0;
        }
        self.was_looping = looping;
        let beat_len = (60.0 / LOOP_BPM * self.sample_rate) as usize;

        // A new library preview (or a stop): swap it in without blocking.
        if self.shared.preview_go.swap(false, Ordering::Acquire) {
            match self.shared.preview.try_lock() {
                Ok(mut slot) => {
                    std::mem::swap(&mut *slot, &mut self.preview.sample);
                    self.preview.pos = 0.0;
                }
                Err(_) => self.shared.preview_go.store(true, Ordering::Release),
            }
        }
        let preview_step = self
            .preview
            .sample
            .as_ref()
            .map_or(1.0, |s| s.sample_rate as f64 / self.sample_rate as f64);
        let mut peak = self.shared.peak() * self.meter_decay.powi(buffer.samples() as i32);

        for (sample_id, mut channel_samples) in buffer.iter_samples().enumerate() {
            // Every MIDI event scheduled at or before this sample.
            while let Some(event) = next_event {
                if event.timing() > sample_id as u32 {
                    break;
                }
                if let NoteEvent::NoteOn { note, velocity, .. } = event {
                    self.trigger(Some(note), velocity);
                }
                next_event = context.next_event();
            }

            if looping {
                if self.loop_countdown == 0 {
                    self.trigger(None, 1.0);
                    self.loop_countdown = beat_len;
                }
                self.loop_countdown -= 1;
            }

            let gain = self.params.output_gain.smoothed.next();
            let (left, right) = match &self.kick {
                Some(kick) => self.voice.next_sample(kick.peek_output_buffer().parts()),
                None => (0.0, 0.0),
            };
            let (left, right) = if self.fx_quiet < fx_tail {
                if !self.voice.is_active() {
                    self.fx_quiet += 1;
                }
                self.fx.process(left, right)
            } else {
                (left, right)
            };
            let (left, right) = self.pad.process(left, right);
            let (pl, pr) = self.preview.next(preview_step);
            let (left, right) = (
                (left + pl * PREVIEW_GAIN) * gain,
                (right + pr * PREVIEW_GAIN) * gain,
            );
            peak = peak.max(left.abs()).max(right.abs());

            let mut channels = channel_samples.iter_mut();
            if let Some(l) = channels.next() {
                *l = left;
            }
            if let Some(r) = channels.next() {
                *r = right;
            }
        }

        self.shared.set_peak(peak);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Kickforge {
    const CLAP_ID: &'static str = "dev.kickforge.kickforge";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Open-source techno kick builder");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::Instrument,
        ClapFeature::Synthesizer,
        ClapFeature::Drum,
        ClapFeature::Stereo,
    ];
}

impl Vst3Plugin for Kickforge {
    const VST3_CLASS_ID: [u8; 16] = *b"KickforgeKick001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Drum];
}

nih_export_clap!(Kickforge);
nih_export_vst3!(Kickforge);
