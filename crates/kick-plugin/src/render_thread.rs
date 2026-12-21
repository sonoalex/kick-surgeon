//! Render thread: keeps the kick buffer in step with the parameters.
//!
//! It polls the parameters every few milliseconds (this catches GUI edits, host
//! automation and state loads alike) and, when the patch changed, renders into the spare
//! buffer of a lock-free triple buffer and publishes it. The audio thread picks up the newest
//! buffer at the next hit. Each render allocates new buffers on the render thread; the old
//! ones are dropped there too (the triple buffer hands the audio thread a buffer to read and
//! never makes it free one), so the audio thread never allocates or frees.

use kick_core::{render_kick_parts, KickParts, KickPatch, Parts};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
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

/// Render statistics, for the editor and for tests.
#[derive(Default)]
pub struct RenderStats {
    pub renders: AtomicU32,
    /// Duration of the last render, in microseconds.
    pub last_render_us: AtomicU32,
    /// Length of the current kick, in milliseconds.
    pub kick_ms: AtomicU32,
    /// Peak of the current kick (linear, f32 bits), before velocity and output gain.
    kick_peak_bits: AtomicU32,
}

impl RenderStats {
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
    /// `patch` returns the current patch; the plugin passes `move || params.patch()`.
    pub fn start(
        mut patch: impl FnMut() -> KickPatch + Send + 'static,
        stats: Arc<RenderStats>,
        sample_rate: f32,
    ) -> (Self, Output<KickBuffer>) {
        let mut first = KickBuffer::default();
        let mut last_patch = patch();
        first.render(&last_patch, sample_rate);
        stats.record(&first, sample_rate);

        let (mut input, output) = triple_buffer(&first);
        let stop = Arc::new(AtomicBool::new(false));

        let handle = std::thread::Builder::new()
            .name("kickforge-render".into())
            .spawn({
                let stop = stop.clone();
                move || {
                    while !stop.load(Ordering::Acquire) {
                        std::thread::sleep(POLL_INTERVAL);
                        let current = patch();
                        if current == last_patch {
                            continue;
                        }
                        let started = Instant::now();
                        input.input_buffer_mut().render(&current, sample_rate);
                        stats.record(input.input_buffer_mut(), sample_rate);
                        input.publish();
                        last_patch = current;
                        stats.last_render_us.store(
                            started.elapsed().as_micros().min(u32::MAX as u128) as u32,
                            Ordering::Relaxed,
                        );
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
        let (thread, output) =
            RenderThread::start(move || source.lock().unwrap().clone(), Arc::default(), SR);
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
