//! Render thread: keeps the kick buffer in step with the parameters.
//!
//! It polls the parameters every few milliseconds (this catches GUI edits, host
//! automation and state loads alike) and, when the patch changed, renders into the spare
//! buffer of a lock-free triple buffer and publishes it. The audio thread picks up the newest
//! buffer at the next hit. Each render allocates new buffers on the render thread; the old
//! ones are dropped there too (the triple buffer hands the audio thread a buffer to read and
//! never makes it free one), so the audio thread never allocates or frees.
//!
//! It also keeps the FX tab's Output view up to date ([`FxPreview`]): the kick before and
//! after the chain. That runs after the kick is published, and when only FX settings change.

use kick_core::{
    apply_fx, loudness_lufs, render_kick_parts, FxSettings, KickParts, KickPatch, Parts,
};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use triple_buffer::{triple_buffer, Output};

/// How often the render thread checks for parameter changes.
const POLL_INTERVAL: Duration = Duration::from_millis(8);

/// One rendered kick, in its fixed and keyed parts.
#[derive(Clone, Default)]
pub struct KickBuffer {
    parts: KickParts,
    /// The kick's root (Hz), for key follow.
    pub root_hz: f32,
    /// The patch it was rendered from.
    pub patch: KickPatch,
}

impl KickBuffer {
    fn render(&mut self, patch: &KickPatch, sample_rate: f32) {
        self.parts = render_kick_parts(patch, sample_rate);
        self.root_hz = patch.root_hz();
        self.patch = patch.clone();
    }

    pub fn parts(&self) -> Parts<'_> {
        self.parts.as_parts()
    }
}

/// The kick before and after the FX chain, for the FX tab's Output view.
#[derive(Default)]
pub struct FxPreview {
    /// Mid (L+R)/2 signals at the render's sample rate.
    pub before: Vec<f32>,
    pub after: Vec<f32>,
    pub before_peak: f32,
    /// Peak of either channel after the chain (linear).
    pub after_peak: f32,
    pub after_lufs: f32,
    pub sample_rate: f32,
}

impl FxPreview {
    fn compute(parts: &KickParts, fx: &FxSettings, sample_rate: f32) -> Self {
        let before = parts.sum();
        let mut after = before.clone();
        apply_fx(fx, sample_rate, &mut after);
        Self {
            before_peak: before.peak(),
            after_peak: after.peak(),
            after_lufs: loudness_lufs(&after, sample_rate),
            before: before.mid(),
            after: after.mid(),
            sample_rate,
        }
    }
}

/// Render statistics, for the editor and for tests.
#[derive(Default)]
pub struct RenderStats {
    /// The FX tab's Output view; replaced (not edited) by the render thread.
    pub fx_preview: Mutex<Arc<FxPreview>>,
    pub renders: AtomicU32,
    /// Duration of the last render, in microseconds.
    pub last_render_us: AtomicU32,
    /// Length of the current kick, in milliseconds.
    pub kick_ms: AtomicU32,
    /// Peak of the current kick (linear, f32 bits), before velocity and output gain.
    kick_peak_bits: AtomicU32,
}

impl RenderStats {
    pub fn fx_preview(&self) -> Arc<FxPreview> {
        self.fx_preview
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_fx_preview(&self, preview: FxPreview) {
        let old = std::mem::replace(
            &mut *self.fx_preview.lock().unwrap_or_else(|e| e.into_inner()),
            Arc::new(preview),
        );
        // Freed here, outside the lock.
        drop(old);
    }

    pub fn kick_peak(&self) -> f32 {
        f32::from_bits(self.kick_peak_bits.load(Ordering::Relaxed))
    }

    fn record(&self, buffer: &KickBuffer, sample_rate: f32) {
        let sum = buffer.parts.sum();
        self.kick_ms.store(
            (sum.len() as f32 / sample_rate * 1000.0).round() as u32,
            Ordering::Relaxed,
        );
        self.kick_peak_bits
            .store(sum.peak().to_bits(), Ordering::Relaxed);
        self.renders.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct RenderThread {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RenderThread {
    /// Renders the current patch synchronously (so a kick is ready before the first note),
    /// then starts the thread. Returns the reading end of the buffer for the audio thread.
    ///
    /// `inputs` returns the current patch and FX settings; the plugin passes
    /// `move || (params.patch(), params.fx.settings())`.
    pub fn start(
        mut inputs: impl FnMut() -> (KickPatch, FxSettings) + Send + 'static,
        stats: Arc<RenderStats>,
        sample_rate: f32,
    ) -> (Self, Output<KickBuffer>) {
        let mut first = KickBuffer::default();
        let (mut last_patch, mut last_fx) = inputs();
        first.render(&last_patch, sample_rate);
        stats.record(&first, sample_rate);
        stats.set_fx_preview(FxPreview::compute(&first.parts, &last_fx, sample_rate));
        // The newest kick, for FX previews when only the FX change.
        let mut last_parts = first.parts.clone();

        let (mut input, output) = triple_buffer(&first);
        let stop = Arc::new(AtomicBool::new(false));

        let handle = std::thread::Builder::new()
            .name("kick-surgeon-render".into())
            .spawn({
                let stop = stop.clone();
                move || {
                    while !stop.load(Ordering::Acquire) {
                        std::thread::sleep(POLL_INTERVAL);
                        let (current, fx) = inputs();
                        let patch_changed = current != last_patch;
                        if !patch_changed && fx == last_fx {
                            continue;
                        }
                        if patch_changed {
                            let started = Instant::now();
                            input.input_buffer_mut().render(&current, sample_rate);
                            stats.record(input.input_buffer_mut(), sample_rate);
                            // Before `publish`, which swaps in an unrelated buffer.
                            last_parts = input.input_buffer_mut().parts.clone();
                            input.publish();
                            last_patch = current;
                            stats.last_render_us.store(
                                started.elapsed().as_micros().min(u32::MAX as u128) as u32,
                                Ordering::Relaxed,
                            );
                        }
                        stats.set_fx_preview(FxPreview::compute(&last_parts, &fx, sample_rate));
                        last_fx = fx;
                    }
                }
            })
            .expect("could not start the render thread");

        (
            Self {
                stop,
                handle: Some(handle),
            },
            output,
        )
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kick_core::{render_kick, KickVoice};
    // `render_kick_parts` comes from the parent module.
    use std::sync::Mutex;

    const SR: f32 = 48_000.0;

    fn start(patch: KickPatch) -> (RenderThread, Output<KickBuffer>, Arc<Mutex<KickPatch>>) {
        let shared = Arc::new(Mutex::new(patch));
        let source = shared.clone();
        let (thread, output) = RenderThread::start(
            move || (source.lock().unwrap().clone(), FxSettings::default()),
            Arc::default(),
            SR,
        );
        (thread, output, shared)
    }

    /// Waits until the render thread publishes a new buffer.
    fn wait_for_update(output: &mut Output<KickBuffer>) -> Duration {
        let started = Instant::now();
        while !output.updated() {
            assert!(started.elapsed() < Duration::from_secs(2), "no new render");
            std::thread::sleep(Duration::from_millis(1));
        }
        started.elapsed()
    }

    #[test]
    fn first_buffer_is_ready_immediately_and_matches_the_renderer() {
        let patch = KickPatch::default();
        let (_thread, mut output, _) = start(patch.clone());
        assert_eq!(output.read().parts, render_kick_parts(&patch, SR));
    }

    #[test]
    fn played_hit_is_bit_exact_with_the_exported_render() {
        // What the plugin plays at rate 1 (no key follow) is exactly what kick-render writes.
        let patch = KickPatch::default();
        let (_thread, mut output, _) = start(patch.clone());
        let kick = output.read().parts();
        let mut voice = KickVoice::new(SR);
        voice.trigger(kick, 1.0, 1.0);
        let (left, right): (Vec<f32>, Vec<f32>) = (0..kick.fixed.len())
            .map(|_| voice.next_sample(kick))
            .unzip();
        let exported = render_kick(&patch, SR);
        assert_eq!(left, exported.left);
        assert_eq!(right, exported.right);
    }

    #[test]
    fn a_parameter_change_is_rendered_and_published() {
        let (_thread, mut output, shared) = start(KickPatch::default());
        output.read();

        let mut changed = KickPatch::default();
        changed.body.end_hz = 60.0;
        changed.body.decay_s = 0.4;
        *shared.lock().unwrap() = changed.clone();

        let latency = wait_for_update(&mut output);
        let buffer = output.read();
        assert_eq!(buffer.patch, changed);
        assert_eq!(buffer.parts.sum(), render_kick(&changed, SR));
        assert!(latency < Duration::from_millis(250), "took {latency:?}");
    }

    #[test]
    fn fx_preview_matches_the_chain_and_playback() {
        let mut fx = FxSettings::default();
        fx.drive.on = true;
        fx.clip.on = true;
        fx.glue.on = true;
        let patch = KickPatch::default();
        let stats: Arc<RenderStats> = Arc::default();
        let (_thread, mut output) = RenderThread::start(
            {
                let patch = patch.clone();
                move || (patch.clone(), fx)
            },
            stats.clone(),
            SR,
        );
        let preview = stats.fx_preview();
        let mut after = render_kick(&patch, SR);
        apply_fx(&fx, SR, &mut after);
        assert_eq!(preview.after, after.mid());
        assert!(preview.after_lufs.is_finite());

        // Playback: voice, then the chain from a reset, as the plugin does for a hit.
        let kick = output.read().parts();
        let mut voice = KickVoice::new(SR);
        let mut chain = kick_core::FxChain::new(SR);
        chain.configure(&fx);
        chain.reset();
        voice.trigger(kick, 1.0, 1.0);
        let played: Vec<(f32, f32)> = (0..kick.len())
            .map(|_| {
                let (l, r) = voice.next_sample(kick);
                chain.process(l, r)
            })
            .collect();
        assert!(played
            .iter()
            .zip(after.left.iter().zip(&after.right))
            .all(|(&(l, r), (&a, &b))| l == a && r == b));
    }

    #[test]
    fn no_render_without_a_change() {
        let (_thread, mut output, _) = start(KickPatch::default());
        output.read();
        std::thread::sleep(POLL_INTERVAL * 5);
        assert!(!output.updated());
    }

    #[test]
    fn stops_when_dropped() {
        let (thread, _output, _) = start(KickPatch::default());
        let started = Instant::now();
        drop(thread);
        assert!(started.elapsed() < Duration::from_millis(200));
    }
}
