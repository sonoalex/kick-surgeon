//! Kick display: renders the current patch with the same renderer the audio uses (at a
//! lower sample rate) and draws the kick (blue), the rumble layer on its own (purple) and the
//! body's pitch envelope on a log-frequency scale (pink).

use kick_core::render_kick_layers;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::RawParamEvent;
use std::sync::Arc;

use super::theme;
use crate::KickforgeParams;

/// Sample rate used for the preview render. Plenty for drawing, cheap to compute.
const PREVIEW_SR: f32 = 16_000.0;
/// Pitch axis range (log scale).
const PITCH_MIN_HZ: f32 = 20.0;
const PITCH_MAX_HZ: f32 = 2_000.0;

pub struct Waveform {
    params: Arc<KickforgeParams>,
    /// Called on a click: the editor plays the kick.
    on_click: Box<dyn Fn(&mut EventContext)>,
}

/// Length of the displayed window, in seconds: long enough to show the whole decay.
pub fn window_seconds(decay_ms: f32) -> f32 {
    (decay_ms * 0.001 * 4.5).clamp(0.25, 2.0)
}

impl Waveform {
    pub fn new(
        cx: &mut Context,
        params: Arc<KickforgeParams>,
        on_click: impl Fn(&mut EventContext) + 'static,
    ) -> Handle<'_, Self> {
        Self {
            params,
            on_click: Box::new(on_click),
        }
        .build(cx, |_| {})
        .cursor(CursorIcon::Hand)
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
        let p = patch.body;
        let window = window_seconds(p.decay_s * 1000.0);

        // Grid: centre line and 5 vertical divisions.
        let mut grid = vg::Path::new();
        for i in 1..5 {
            let x = b.x + b.w * i as f32 / 5.0;
            grid.move_to(x, b.y);
            grid.line_to(x, b.y + b.h);
        }
        let mut grid_paint = vg::Paint::color(theme::vg(theme::TRACK));
        grid_paint.set_line_width(1.0 * s);
        canvas.stroke_path(&grid, &grid_paint);

        let mut centre = vg::Path::new();
        centre.move_to(b.x, b.y + b.h / 2.0);
        centre.line_to(b.x + b.w, b.y + b.h / 2.0);
        grid_paint.set_color(theme::vg(theme::RULE));
        canvas.stroke_path(&centre, &grid_paint);

        // Render the kick and each layer, then draw min/max per pixel column.
        let (kick, layers) = render_kick_layers(&patch, PREVIEW_SR);
        let n = (window * PREVIEW_SR) as usize;
        let fit = |mut x: Vec<f32>| {
            x.resize(n, 0.0);
            x
        };
        let mid = b.y + b.h / 2.0;
        let half = b.h / 2.0 * 0.92;
        let columns = (b.w.max(1.0) as usize).max(1);
        let envelope = |samples: &[f32]| {
            let mut path = vg::Path::new();
            for col in 0..columns {
                let i0 = col * samples.len() / columns;
                let i1 = ((col + 1) * samples.len() / columns)
                    .max(i0 + 1)
                    .min(samples.len());
                let (lo, hi) = samples[i0..i1]
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
                let x = b.x + col as f32 + 0.5;
                path.move_to(x, mid - hi.clamp(-1.0, 1.0) * half);
                path.line_to(x, mid - lo.clamp(-1.0, 1.0) * half);
            }
            path
        };

        let mut paint = vg::Paint::color(theme::vga(theme::BLUE, 170));
        paint.set_line_width(1.2 * s);
        canvas.stroke_path(&envelope(&fit(kick.mid())), &paint);
        if patch.synth_gains().2 > 0.0 {
            paint.set_color(theme::vga(theme::PURPLE, 220));
            canvas.stroke_path(&envelope(&fit(layers.rumble)), &paint);
        }

        // Pitch envelope.
        let (lmin, lmax) = (PITCH_MIN_HZ.ln(), PITCH_MAX_HZ.ln());
        let mut pitch = vg::Path::new();
        let steps = (b.w / (2.0 * s)).max(2.0) as usize;
        for i in 0..=steps {
            let t = window * i as f32 / steps as f32;
            let hz = p.pitch_hz(t).clamp(PITCH_MIN_HZ, PITCH_MAX_HZ);
            let x = b.x + b.w * i as f32 / steps as f32;
            let y = b.y + b.h - (hz.ln() - lmin) / (lmax - lmin) * b.h;
            if i == 0 {
                pitch.move_to(x, y);
            } else {
                pitch.line_to(x, y);
            }
        }
        let mut pitch_paint = vg::Paint::color(theme::vg(theme::PINK));
        pitch_paint.set_line_width(2.0 * s);
        pitch_paint.set_line_join(vg::LineJoin::Round);
        canvas.stroke_path(&pitch, &pitch_paint);
    }
}
