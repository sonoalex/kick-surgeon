//! The round logo mark from the mockup: a yellow wave on a dark disc.

use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;

use super::theme;

pub struct Logo;

impl Logo {
    pub fn new(cx: &mut Context) -> Handle<'_, Self> {
        Self.build(cx, |_| {})
    }
}

impl View for Logo {
    fn element(&self) -> Option<&'static str> {
        Some("kick-logo")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w == 0.0 || b.h == 0.0 {
            return;
        }
        // Drawn on a 32x32 grid, scaled to the bounds.
        let u = b.w.min(b.h) / 32.0;
        let (ox, oy) = (b.x, b.y);
        let p = |x: f32, y: f32| (ox + x * u, oy + y * u);

        let mut disc = vg::Path::new();
        disc.circle(ox + 16.0 * u, oy + 16.0 * u, 15.0 * u);
        canvas.fill_path(&disc, &vg::Paint::color(theme::vg(theme::RAISED)));

        // M6 16 Q10 4 13 16 T19 16 T23 16 T27 16 (the mockup's path)
        let mut wave = vg::Path::new();
        let (x, y) = p(6.0, 16.0);
        wave.move_to(x, y);
        for (cx1, cy1, x2, y2) in [
            (10.0, 4.0, 13.0, 16.0),
            (16.0, 28.0, 19.0, 16.0),
            (22.0, 4.0, 23.0, 16.0),
            (24.0, 28.0, 27.0, 16.0),
        ] {
            let (ax, ay) = p(cx1, cy1);
            let (bx, by) = p(x2, y2);
            wave.quad_to(ax, ay, bx, by);
        }
        let mut stroke = vg::Paint::color(theme::vg(theme::YELLOW));
        stroke.set_line_width(2.4 * u);
        stroke.set_line_cap(vg::LineCap::Round);
        canvas.stroke_path(&wave, &stroke);
    }
}
