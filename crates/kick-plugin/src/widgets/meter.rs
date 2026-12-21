//! Vertical output meter: two bars (L/R), green → yellow → pink towards 0 dBFS.

use nih_plug::prelude::util;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;

use super::theme;

/// Bottom of the scale.
const MIN_DB: f32 = -48.0;
const BAR_W: f32 = 7.0;
const GAP: f32 = 3.0;

pub struct Meter<L: Lens<Target = f32>> {
    /// Linear peak gain.
    level: L,
}

impl<L: Lens<Target = f32>> Meter<L> {
    pub fn new(cx: &mut Context, level: L) -> Handle<'_, Self> {
        Self { level }
            .build(cx, |_| {})
            // Redraw whenever the level changes.
            .bind(level, |mut handle, _| handle.needs_redraw())
    }
}

impl<L: Lens<Target = f32>> View for Meter<L> {
    fn element(&self) -> Option<&'static str> {
        Some("kick-meter")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w == 0.0 || b.h == 0.0 {
            return;
        }
        let s = cx.scale_factor();
        let db = util::gain_to_db(self.level.get(cx).max(1e-6));
        let fill = ((db - MIN_DB) / -MIN_DB).clamp(0.0, 1.0);

        let (bw, gap) = (BAR_W * s, GAP * s);
        let left = b.x + (b.w - 2.0 * bw - gap) / 2.0;
        let fill_h = b.h * fill;

        let gradient = vg::Paint::linear_gradient_stops(
            0.0,
            b.y + b.h,
            0.0,
            b.y,
            [
                (0.0, theme::vg(theme::GREEN)),
                (0.7, theme::vg(theme::GREEN)),
                (0.88, theme::vg(theme::YELLOW)),
                (1.0, theme::vg(theme::PINK)),
            ],
        );

        for i in 0..2 {
            let x = left + i as f32 * (bw + gap);
            let mut track = vg::Path::new();
            track.rounded_rect(x, b.y, bw, b.h, bw / 2.0);
            canvas.fill_path(&track, &vg::Paint::color(theme::vg(theme::RAISED)));
            if fill > 0.0 {
                let mut bar = vg::Path::new();
                bar.rounded_rect(x, b.y + b.h - fill_h, bw, fill_h, bw / 2.0);
                canvas.fill_path(&bar, &gradient);
            }
        }
    }
}
