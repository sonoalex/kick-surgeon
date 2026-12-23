//! Kick Surgeon plugin: wraps `kick-core` as a CLAP and VST3 instrument.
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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use triple_buffer::Output;

mod compat;
mod dragout;
mod editor;
mod export;
mod fx_params;
mod history;
mod latency;
mod library;
mod params;
mod presets;
mod render_thread;
mod samples;
mod tuning;
mod widgets;

pub use params::KickSurgeonParams;
use render_thread::{KickBuffer, RenderStats, RenderThread};

/// How long the FX chain runs on after a hit ends.
const FX_TAIL_SECONDS: f32 = 0.5;

/// Tempo of the editor's preview loop.
pub const LOOP_BPM: f32 = 128.0;

pub struct KickSurgeon {
    params: Arc<KickSurgeonParams>,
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
    /// Preview loop: a kick on every beat at `loop_bpm()`.
    pub looping: AtomicBool,
    /// The preview loop's tempo (f32 bits; 0 = [`LOOP_BPM`]). Kept while the plugin is loaded.
    loop_bpm_bits: AtomicU32,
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
    /// The latest output, for the editor's live spectrum.
    pub scope: Scope,
    /// Undo / redo of the whole kick. Kept here, not in the editor, so it survives closing
    /// and reopening the window (for the plugin's lifetime; it is not saved in the project).
    /// Only the GUI thread touches it.
    pub history: Mutex<history::History<history::Snapshot>>,
    /// Library rolls without repeats (RND and Randomise with samples). GUI thread only.
    pub roller: Mutex<library::Roller>,
}

/// Samples the [`Scope`] keeps (a power of two).
pub const SCOPE_LEN: usize = 16_384;

/// The newest output samples (mid), written by the audio thread and read by the editor
/// without locks. A read may see a few samples of the next block: harmless for an analyser.
pub struct Scope {
    buf: Box<[AtomicU32]>,
    /// Samples written so far (wrapping); the next one goes to `written % SCOPE_LEN`.
    written: AtomicUsize,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            buf: (0..SCOPE_LEN).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicUsize::new(0),
        }
    }
}

impl Scope {
    /// How many samples have been written: changes whenever audio is processed.
    pub fn written(&self) -> usize {
        self.written.load(Ordering::Acquire)
    }

    /// Copies the newest `out.len()` samples (at most [`SCOPE_LEN`]), oldest first.
    pub fn read_latest(&self, out: &mut [f32]) {
        let end = self.written();
        let n = out.len().min(SCOPE_LEN);
        for (i, v) in out[..n].iter_mut().enumerate() {
            let at = end.wrapping_sub(n - i) % SCOPE_LEN;
            *v = f32::from_bits(self.buf[at].load(Ordering::Relaxed));
        }
    }

    /// Audio thread: writes sample number `at` (counting on from `written`). The editor
    /// sees it after [`Scope::publish`].
    #[inline]
    fn store(&self, at: usize, v: f32) {
        self.buf[at % SCOPE_LEN].store(v.to_bits(), Ordering::Relaxed);
    }

    fn publish(&self, written: usize) {
        self.written.store(written, Ordering::Release);
    }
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

    pub fn loop_bpm(&self) -> f32 {
        match f32::from_bits(self.loop_bpm_bits.load(Ordering::Relaxed)) {
            b if b > 0.0 => b,
            _ => LOOP_BPM,
        }
    }

    pub fn set_loop_bpm(&self, bpm: f32) {
        self.loop_bpm_bits.store(bpm.to_bits(), Ordering::Relaxed);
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
    fn scope_returns_the_newest_samples_in_order() {
        let scope = Scope::default();
        let mut at = scope.written();
        for i in 0..SCOPE_LEN + 10 {
            scope.store(at, i as f32);
            at = at.wrapping_add(1);
        }
        scope.publish(at);
        let mut out = [0.0; 4];
        scope.read_latest(&mut out);
        let last = (SCOPE_LEN + 9) as f32;
        assert_eq!(out, [last - 3.0, last - 2.0, last - 1.0, last]);
    }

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

impl Default for KickSurgeon {
    fn default() -> Self {
        Self {
            params: Arc::new(KickSurgeonParams::default()),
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

impl KickSurgeon {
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

impl Plugin for KickSurgeon {
    const NAME: &'static str = "Kick Surgeon";
    const VENDOR: &'static str = "Kick Surgeon";
    const URL: &'static str = "https://github.com/sonoalex/kick-surgeon";
    const EMAIL: &'static str = "";
    /// Saved in every state (`PluginState::version`). A state from an older version that needs
    /// changes before it loads goes through `filter_state`; see `compat.rs` for the rules.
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
        let beat_len = (60.0 / self.shared.loop_bpm() * self.sample_rate) as usize;
        // A faster tempo takes effect from the next beat, not after the old, longer one.
        self.loop_countdown = self.loop_countdown.min(beat_len);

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
        let mut scope_at = self.shared.scope.written();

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
            self.shared.scope.store(scope_at, 0.5 * (left + right));
            scope_at = scope_at.wrapping_add(1);

            let mut channels = channel_samples.iter_mut();
            if let Some(l) = channels.next() {
                *l = left;
            }
            if let Some(r) = channels.next() {
                *r = right;
            }
        }

        self.shared.set_peak(peak);
        self.shared.scope.publish(scope_at);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for KickSurgeon {
    const CLAP_ID: &'static str = "dev.kicksurgeon.kicksurgeon";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Open-source techno kick builder");
    const CLAP_MANUAL_URL: Option<&'static str> =
        Some("https://github.com/sonoalex/kick-surgeon/blob/main/docs/MANUAL.md");
    const CLAP_SUPPORT_URL: Option<&'static str> =
        Some("https://github.com/sonoalex/kick-surgeon/issues");
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::Instrument,
        ClapFeature::Synthesizer,
        ClapFeature::Drum,
        ClapFeature::Stereo,
    ];
}

impl Vst3Plugin for KickSurgeon {
    const VST3_CLASS_ID: [u8; 16] = *b"KickSurgeonKick1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Drum];
}

nih_export_clap!(KickSurgeon);
nih_export_vst3!(KickSurgeon);
