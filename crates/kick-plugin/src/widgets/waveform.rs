//! Kick display (Synth tab), in three views:
//!
//! - **Waveform**: the kick (blue), the rumble layer on its own (purple) and the body's pitch
//!   envelope on a log-frequency scale (pink).
//! - **Spectrum**: the kick (white, filled) and each synth layer, 16 Hz to 16 kHz on a log
//!   axis, smoothed to 1/12 octave, 0 dB at the kick's loudest band; a pink line marks the
//!   body's end pitch. Over it, in green, a live analyser of the plugin's output (an FFT of
//!   the newest 8192 samples every frame, instant rise, 36 dB/s fall, and a peak hold).
//! - **Envelopes**: each layer's peak level in dB over time, and the pitch envelope.
//!
//! All three render the current patch with the same renderer the audio uses, at a lower
//! sample rate. The spectrum needs a longer FFT, so it is cached per patch.

use kick_core::analysis::{analyser_dbfs, log_spectrum_db, peak_envelope_db};
use kick_core::{render_kick_layers, KickPatch};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::RawParamEvent;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use super::theme::{self, Rgb};
use crate::{export, KickSurgeonParams, Shared};

/// Sample rate of the waveform and envelope renders. Plenty for drawing, cheap to compute.
const PREVIEW_SR: f32 = 16_000.0;
/// Sample rate of the spectrum render: its Nyquist is the top of the axis.
const SPECTRUM_SR: f32 = 32_000.0;
/// Pitch axis range (log scale).
const PITCH_MIN_HZ: f32 = 20.0;
const PITCH_MAX_HZ: f32 = 2_000.0;
/// Spectrum axis range (log scale): three decades, labelled every half decade.
pub const SPECTRUM_MIN_HZ: f32 = 16.0;
pub const SPECTRUM_MAX_HZ: f32 = 16_000.0;
/// Labels for the spectrum axis at 0, 1/6, ... 6/6 of its width.
pub const SPECTRUM_LABELS: [&str; 7] = ["16 Hz", "50", "160", "500", "1.6k", "5k", "16k"];
/// Points on the spectrum curve.
const SPECTRUM_POINTS: usize = 480;
/// Level range of the Spectrum and Envelopes views, dB below the top.
pub const DB_RANGE: f32 = 60.0;
/// Live analyser: FFT size, points on its curve, and its ballistics.
const LIVE_FFT: usize = 8192;
const LIVE_POINTS: usize = 240;
const LIVE_FALL_DB_PER_S: f32 = 36.0;
const LIVE_HOLD_S: f32 = 0.8;
const LIVE_PEAK_FALL_DB_PER_S: f32 = 24.0;
/// Below this the live curve is not drawn.
const SILENT_DB: f32 = -150.0;

/// The live analyser's state: the displayed curve and its peak hold.
struct Live {
    db: Vec<f32>,
    peak: Vec<f32>,
    /// Seconds each peak has been held.
    held: Vec<f32>,
    last: Option<Instant>,
    written: usize,
    samples: Vec<f32>,
}

impl Live {
    fn new() -> Self {
        Self {
            db: vec![-200.0; LIVE_POINTS],
            peak: vec![-200.0; LIVE_POINTS],
            held: vec![0.0; LIVE_POINTS],
            last: None,
            written: 0,
            samples: vec![0.0; LIVE_FFT],
        }
    }

    /// Analyses the newest output and moves the curve towards it.
    fn update(&mut self, shared: &Shared) {
        let now = Instant::now();
        let dt = self
            .last
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32())
            .min(0.2);
        self.last = Some(now);
        let written = shared.scope.written();
        let fresh = written != self.written;
        self.written = written;
        let new = if fresh {
            shared.scope.read_latest(&mut self.samples);
            let sr = Some(shared.sample_rate())
                .filter(|&r| r > 0.0)
                .unwrap_or(export::FALLBACK_RATE);
            analyser_dbfs(
                &self.samples,
                sr,
                SPECTRUM_MIN_HZ,
                SPECTRUM_MAX_HZ.min(sr / 2.0),
                LIVE_POINTS,
                1.0 / 6.0,
            )
        } else {
            vec![-200.0; LIVE_POINTS]
        };
        for i in 0..LIVE_POINTS {
            self.db[i] = new[i].max(self.db[i] - LIVE_FALL_DB_PER_S * dt);
            if self.db[i] >= self.peak[i] {
                self.peak[i] = self.db[i];
                self.held[i] = 0.0;
            } else {
                self.held[i] += dt;
                if self.held[i] > LIVE_HOLD_S {
                    self.peak[i] -= LIVE_PEAK_FALL_DB_PER_S * dt;
                }
            }
        }
    }

    fn audible(&self) -> bool {
        self.peak.iter().any(|&v| v > SILENT_DB)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Data)]
pub enum DisplayMode {
    Waveform,
    Spectrum,
    Envelopes,
}

/// Length of the displayed window, in seconds: long enough to show the whole decay.
pub fn window_seconds(decay_ms: f32) -> f32 {
    (decay_ms * 0.001 * 4.5).clamp(0.25, 2.0)
}

/// Spectra in dB, with 0 dB at the kick's loudest point.
struct Spectra {
    kick: Vec<f32>,
    layers: Vec<(Rgb, Vec<f32>)>,
}

impl Spectra {
    fn compute(patch: &KickPatch) -> Self {
        let (kick, layers) = render_kick_layers(patch, SPECTRUM_SR);
        let spectrum = |x: &[f32]| {
            log_spectrum_db(
                x,
                SPECTRUM_SR,
                SPECTRUM_MIN_HZ,
                SPECTRUM_MAX_HZ,
                SPECTRUM_POINTS,
                1.0 / 12.0,
            )
        };
        let mut kick = spectrum(&kick.mid());
        let top = kick.iter().copied().fold(f32::MIN, f32::max);
        for v in kick.iter_mut() {
            *v -= top;
        }
        let layers = audible_layers(patch, &layers)
            .into_iter()
            .map(|(color, x)| {
                let mut db = spectrum(x);
                for v in db.iter_mut() {
                    *v -= top;
                }
                (color, db)
            })
            .collect();
        Self { kick, layers }
    }
}

/// The synth layers that are heard, with their colours (as in the layer mix).
fn audible_layers<'a>(
    patch: &KickPatch,
    layers: &'a kick_core::LayerRenders,
) -> Vec<(Rgb, &'a [f32])> {
    let (click, body, rumble) = patch.synth_gains();
    [
        (click, theme::YELLOW, &layers.click),
        (body, theme::BLUE, &layers.body),
        (rumble, theme::PURPLE, &layers.rumble),
    ]
    .into_iter()
    .filter(|(gain, ..)| *gain > 0.0)
    .map(|(_, color, x)| (color, x.as_slice()))
    .collect()
}

pub struct Waveform {
    params: Arc<KickSurgeonParams>,
    shared: Arc<Shared>,
    mode: DisplayMode,
    live: RefCell<Live>,
    /// The last spectrum and the patch it is for.
    spectra: RefCell<Option<(KickPatch, Rc<Spectra>)>>,
    /// Called on a click: the editor plays the kick.
    on_click: Box<dyn Fn(&mut EventContext)>,
}

impl Waveform {
    pub fn new(
        cx: &mut Context,
        params: Arc<KickSurgeonParams>,
        shared: Arc<Shared>,
        mode: DisplayMode,
        on_click: impl Fn(&mut EventContext) + 'static,
    ) -> Handle<'_, Self> {
        Self {
            params,
            shared,
            mode,
            live: RefCell::new(Live::new()),
            spectra: RefCell::new(None),
            on_click: Box::new(on_click),
        }
        .build(cx, |_| {})
        .cursor(CursorIcon::Hand)
    }

    fn spectra(&self, patch: &KickPatch) -> Rc<Spectra> {
        let mut cache = self.spectra.borrow_mut();
        match &*cache {
            Some((p, s)) if p == patch => s.clone(),
            _ => {
                let s = Rc::new(Spectra::compute(patch));
                *cache = Some((patch.clone(), s.clone()));
                s
            }
        }
    }
}

impl View for Waveform {
    fn element(&self) -> Option<&'static str> {
        Some("kick-waveform")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::ParametersChanged) {
                cx.needs_redraw();
            }
        });
        event.map(|e: &WindowEvent, meta| {
            if let WindowEvent::MouseDown(MouseButton::Left) = e {
                (self.on_click)(cx);
                meta.consume();
            }
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w < 2.0 || b.h < 2.0 {
            return;
        }
        let s = cx.scale_factor();
        let patch = self.params.patch();
        match self.mode {
            DisplayMode::Waveform => draw_waveform(canvas, b, s, &patch),
            DisplayMode::Spectrum => {
                draw_spectrum(canvas, b, s, &patch, &self.spectra(&patch));
                let mut live = self.live.borrow_mut();
                live.update(&self.shared);
                draw_live(canvas, b, s, &live);
            }
            DisplayMode::Envelopes => draw_envelopes(canvas, b, s, &patch),
        }
    }
}

/// Vertical grid lines at `divisions` equal steps, and horizontal ones at `rows`.
fn grid(canvas: &mut Canvas, b: BoundingBox, s: f32, divisions: usize, rows: &[f32]) {
    let mut path = vg::Path::new();
    for i in 1..divisions {
        let x = b.x + b.w * i as f32 / divisions as f32;
        path.move_to(x, b.y);
        path.line_to(x, b.y + b.h);
    }
    for &r in rows {
        let y = b.y + b.h * r;
        path.move_to(b.x, y);
        path.line_to(b.x + b.w, y);
    }
    let mut paint = vg::Paint::color(theme::vg(theme::TRACK));
    paint.set_line_width(1.0 * s);
    canvas.stroke_path(&path, &paint);
}

/// Horizontal lines every 12 dB over [`DB_RANGE`].
fn db_rows() -> Vec<f32> {
    (1..(DB_RANGE / 12.0) as usize)
        .map(|i| i as f32 * 12.0 / DB_RANGE)
        .collect()
}

/// y for a level in dB (0 at the top, -[`DB_RANGE`] at the bottom).
fn db_y(b: BoundingBox, db: f32) -> f32 {
    b.y + (-db / DB_RANGE).clamp(0.0, 1.0) * b.h
}

fn polyline(points: impl Iterator<Item = (f32, f32)>) -> vg::Path {
    let mut path = vg::Path::new();
    for (i, (x, y)) in points.enumerate() {
        if i == 0 {
            path.move_to(x, y);
        } else {
            path.line_to(x, y);
        }
    }
    path
}

fn stroke(canvas: &mut Canvas, path: &vg::Path, color: vg::Color, width: f32) {
    let mut paint = vg::Paint::color(color);
    paint.set_line_width(width);
    paint.set_line_join(vg::LineJoin::Round);
    canvas.stroke_path(path, &paint);
}

/// The body's pitch over the window, on the log pitch axis.
fn pitch_path(b: BoundingBox, s: f32, patch: &KickPatch, window: f32) -> vg::Path {
    let (lmin, lmax) = (PITCH_MIN_HZ.ln(), PITCH_MAX_HZ.ln());
    let steps = (b.w / (2.0 * s)).max(2.0) as usize;
    polyline((0..=steps).map(|i| {
        let t = window * i as f32 / steps as f32;
        let hz = patch.body.pitch_hz(t).clamp(PITCH_MIN_HZ, PITCH_MAX_HZ);
        (
            b.x + b.w * i as f32 / steps as f32,
            b.y + b.h - (hz.ln() - lmin) / (lmax - lmin) * b.h,
        )
    }))
}

fn draw_waveform(canvas: &mut Canvas, b: BoundingBox, s: f32, patch: &KickPatch) {
    let window = window_seconds(patch.body.decay_s * 1000.0);
    grid(canvas, b, s, 6, &[]);
    let mut centre = vg::Path::new();
    centre.move_to(b.x, b.y + b.h / 2.0);
    centre.line_to(b.x + b.w, b.y + b.h / 2.0);
    stroke(canvas, &centre, theme::vg(theme::RULE), 1.0 * s);

    // Render the kick and each layer, then draw min/max per pixel column.
    let (kick, layers) = render_kick_layers(patch, PREVIEW_SR);
    let n = (window * PREVIEW_SR) as usize;
    let fit = |mut x: Vec<f32>| {
        x.resize(n, 0.0);
        x
    };
    stroke(
        canvas,
        &super::draw::min_max_path(&fit(kick.mid()), b, 0.92),
        theme::vga(theme::BLUE, 170),
        1.2 * s,
    );
    if patch.synth_gains().2 > 0.0 {
        stroke(
            canvas,
            &super::draw::min_max_path(&fit(layers.rumble), b, 0.92),
            theme::vga(theme::PURPLE, 220),
            1.2 * s,
        );
    }
    stroke(
        canvas,
        &pitch_path(b, s, patch, window),
        theme::vg(theme::PINK),
        2.0 * s,
    );
}

fn draw_spectrum(canvas: &mut Canvas, b: BoundingBox, s: f32, patch: &KickPatch, sp: &Spectra) {
    grid(canvas, b, s, SPECTRUM_LABELS.len() - 1, &db_rows());
    let x_of = |i: usize| b.x + b.w * i as f32 / (SPECTRUM_POINTS - 1) as f32;
    let curve = |db: &[f32]| polyline(db.iter().enumerate().map(|(i, &v)| (x_of(i), db_y(b, v))));

    // The kick: a filled area and its outline.
    let mut area = curve(&sp.kick);
    area.line_to(b.x + b.w, b.y + b.h);
    area.line_to(b.x, b.y + b.h);
    area.close();
    canvas.fill_path(&area, &vg::Paint::color(theme::vga(theme::TEXT, 28)));
    for (color, db) in &sp.layers {
        stroke(canvas, &curve(db), theme::vga(*color, 230), 1.5 * s);
    }
    stroke(
        canvas,
        &curve(&sp.kick),
        theme::vga(theme::TEXT, 220),
        1.5 * s,
    );

    // The body's end pitch.
    let hz = patch.body.end_hz;
    if (SPECTRUM_MIN_HZ..SPECTRUM_MAX_HZ).contains(&hz) {
        let x = b.x + b.w * (hz / SPECTRUM_MIN_HZ).ln() / (SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ).ln();
        let mut marker = vg::Path::new();
        let dash = 4.0 * s;
        let mut y = b.y;
        while y < b.y + b.h {
            marker.move_to(x, y);
            marker.line_to(x, (y + dash).min(b.y + b.h));
            y += 2.0 * dash;
        }
        stroke(canvas, &marker, theme::vga(theme::PINK, 200), 1.0 * s);
    }
}

fn draw_live(canvas: &mut Canvas, b: BoundingBox, s: f32, live: &Live) {
    if !live.audible() {
        return;
    }
    let x_of = |i: usize| b.x + b.w * i as f32 / (LIVE_POINTS - 1) as f32;
    let curve = |db: &[f32]| polyline(db.iter().enumerate().map(|(i, &v)| (x_of(i), db_y(b, v))));
    let mut area = curve(&live.db);
    area.line_to(b.x + b.w, b.y + b.h);
    area.line_to(b.x, b.y + b.h);
    area.close();
    canvas.fill_path(&area, &vg::Paint::color(theme::vga(theme::GREEN, 40)));
    stroke(
        canvas,
        &curve(&live.db),
        theme::vga(theme::GREEN, 230),
        1.5 * s,
    );
    stroke(
        canvas,
        &curve(&live.peak),
        theme::vga(theme::GREEN, 110),
        1.0 * s,
    );
}

fn draw_envelopes(canvas: &mut Canvas, b: BoundingBox, s: f32, patch: &KickPatch) {
    let window = window_seconds(patch.body.decay_s * 1000.0);
    grid(canvas, b, s, 6, &db_rows());

    let (kick, layers) = render_kick_layers(patch, PREVIEW_SR);
    let n = (window * PREVIEW_SR) as usize;
    let columns = (b.w / (2.0 * s)).max(2.0) as usize;
    let envelope = |x: &[f32]| {
        let mut x = x.to_vec();
        x.resize(n, 0.0);
        let db = peak_envelope_db(&x, columns);
        polyline(
            db.iter()
                .enumerate()
                .map(|(i, &v)| (b.x + b.w * (i as f32 + 0.5) / columns as f32, db_y(b, v))),
        )
    };
    for (color, x) in audible_layers(patch, &layers) {
        stroke(canvas, &envelope(x), theme::vga(color, 230), 1.5 * s);
    }
    stroke(
        canvas,
        &envelope(&kick.mid()),
        theme::vga(theme::TEXT, 200),
        1.5 * s,
    );
    stroke(
        canvas,
        &pitch_path(b, s, patch, window),
        theme::vga(theme::PINK, 230),
        2.0 * s,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use kick_core::analysis::log_frequency;

    #[test]
    fn spectrum_labels_sit_at_half_decades() {
        let ratio = SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ;
        for (i, label) in SPECTRUM_LABELS.iter().enumerate() {
            let hz = SPECTRUM_MIN_HZ * ratio.powf(i as f32 / 6.0);
            let shown: f32 = match label.trim_end_matches(" Hz") {
                l if l.ends_with('k') => l.trim_end_matches('k').parse::<f32>().unwrap() * 1000.0,
                l => l.parse().unwrap(),
            };
            assert!((shown / hz).log2().abs() < 0.03, "{label}: {hz}");
        }
        let last = log_frequency(
            SPECTRUM_POINTS - 1,
            SPECTRUM_POINTS,
            SPECTRUM_MIN_HZ,
            SPECTRUM_MAX_HZ,
        );
        assert!((last / SPECTRUM_MAX_HZ - 1.0).abs() < 1e-4);
    }

    #[test]
    fn spectrum_tops_at_zero_db_and_follows_the_layers() {
        let patch = KickPatch::default();
        let sp = Spectra::compute(&patch);
        assert_eq!(sp.kick.len(), SPECTRUM_POINTS);
        let top = sp.kick.iter().copied().fold(f32::MIN, f32::max);
        assert!(top.abs() < 1e-4);
        assert_eq!(
            sp.layers.len(),
            audible_layers(&patch, &Default::default()).len()
        );
    }
}
