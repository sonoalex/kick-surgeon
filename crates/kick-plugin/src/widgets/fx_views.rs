//! FX tab views: each module's curve, and the kick before and after the chain.

use kick_core::fx::{ClipFx, FxChain, FxSettings, Module};
use kick_core::gain_to_db;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::RawParamEvent;
use std::f32::consts::TAU;
use std::sync::Arc;

use super::theme::{self, Rgb};
use crate::render_thread::RenderStats;
use crate::KickSurgeonParams;

/// Sample rate for the curves that run audio through a module (Transient).
const CURVE_SR: f32 = 8_000.0;
/// Frequency axis of the EQ and Filter curves.
const F_MIN: f32 = 20.0;
const F_MAX: f32 = 20_000.0;

/// A module's curve: a grey reference (what goes in) and the module's effect in its colour.
pub struct FxCurve {
    params: Arc<KickSurgeonParams>,
    module: Module,
    color: Rgb,
}

impl FxCurve {
    pub fn new(
        cx: &mut Context,
        params: Arc<KickSurgeonParams>,
        module: Module,
        color: Rgb,
    ) -> Handle<'_, Self> {
        Self {
            params,
            module,
            color,
        }
        .build(cx, |_| {})
    }
}

/// Points in 0..1 (x right, y up) of the reference and the effect.
type Curves = (Vec<(f32, f32)>, Vec<(f32, f32)>);

fn line(n: usize, f: impl Fn(f32) -> f32) -> Vec<(f32, f32)> {
    (0..=n)
        .map(|i| {
            let u = i as f32 / n as f32;
            (u, f(u))
        })
        .collect()
}

/// Log frequency at `u` in 0..1.
fn freq(u: f32) -> f32 {
    F_MIN * (F_MAX / F_MIN).powf(u)
}

/// A decaying 55 Hz tone with a short attack, for the curves that need audio.
fn test_tone(seconds: f32) -> Vec<f32> {
    let n = (seconds * CURVE_SR) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / CURVE_SR;
            (TAU * 55.0 * t).sin() * (-t / 0.12).exp() * (t / 0.002).min(1.0) * 0.8
        })
        .collect()
}

/// Peak envelope in `columns` bins.
fn envelope(x: &[f32], columns: usize) -> Vec<f32> {
    (0..columns)
        .map(|c| {
            let a = c * x.len() / columns;
            let b = ((c + 1) * x.len() / columns).max(a + 1).min(x.len());
            x[a..b].iter().fold(0.0f32, |m, v| m.max(v.abs()))
        })
        .collect()
}

fn curves(module: Module, s: &FxSettings) -> Curves {
    let sr = 48_000.0;
    match module {
        Module::Drive => {
            let d = s.drive;
            let reference = line(2, |u| u);
            let effect = line(80, |u| {
                let x = u * 2.0 - 1.0;
                let wet = x + (d.transfer(x) - x) * d.mix;
                let y = wet * kick_core::db_to_gain(d.out_db);
                (y.clamp(-1.2, 1.2) + 1.0) / 2.0
            });
            (reference, effect)
        }
        Module::Eq => {
            // ±12 dB over the height.
            let reference = line(2, |_| 0.5);
            let effect = line(120, |u| 0.5 + s.eq.response_db(freq(u), sr) / 24.0);
            (reference, effect)
        }
        Module::Filter => {
            // 0 dB near the top, −30 dB at the bottom.
            let top = 0.88;
            let reference = line(2, |_| top);
            let effect = line(120, |u| {
                top + s.filter.response_db(freq(u), sr).max(-30.0) / 30.0 * top
            });
            (reference, effect)
        }
        Module::Glue => {
            // Input −48..0 dB across, output −48..0 dB up.
            let g = s.glue;
            let reference = line(2, |u| u);
            let effect = line(80, |u| (g.static_out_db(-48.0 + 48.0 * u) + 48.0) / 48.0);
            (reference, effect)
        }
        Module::Transient => {
            let x = test_tone(0.6);
            let mut only = FxSettings {
                order: std::array::from_fn(|i| (i == 0).then_some(Module::Transient)),
                ..*s
            };
            only.transient.on = true;
            let mut chain = FxChain::new(CURVE_SR);
            chain.configure(&only);
            chain.reset();
            let y: Vec<f32> = x.iter().map(|&v| chain.process(v, v).0).collect();
            let (ex, ey) = (envelope(&x, 100), envelope(&y, 100));
            let to_points = |e: &[f32]| {
                e.iter()
                    .enumerate()
                    .map(|(i, v)| (i as f32 / (e.len() - 1) as f32, (v / 1.6).min(1.0)))
                    .collect()
            };
            (to_points(&ex), to_points(&ey))
        }
        Module::Limiter => {
            // Input −36..+6 dBFS across, output on the same scale up.
            let l = s.limit;
            let (lo, hi) = (-36.0, 6.0);
            let reference = line(2, |u| u);
            let effect = line(80, |u| {
                (l.static_out_db(lo + (hi - lo) * u) - lo) / (hi - lo)
            });
            (reference, effect)
        }
        Module::Clipper => {
            let c: ClipFx = s.clip;
            let gain = kick_core::db_to_gain(c.gain_db);
            let input = |u: f32| (TAU * 3.2 * u).sin() * (-u / 0.6).exp() * gain * 0.9;
            let reference = line(150, |u| 0.5 + input(u).clamp(-1.3, 1.3) * 0.36);
            let effect = line(150, |u| 0.5 + c.curve(input(u)) * 0.36);
            (reference, effect)
        }
    }
}

fn path(points: &[(f32, f32)], b: BoundingBox) -> vg::Path {
    let mut p = vg::Path::new();
    for (i, &(u, v)) in points.iter().enumerate() {
        let (x, y) = (b.x + u * b.w, b.y + (1.0 - v.clamp(-0.05, 1.05)) * b.h);
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    p
}

impl View for FxCurve {
    fn element(&self) -> Option<&'static str> {
        Some("fx-curve")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::ParametersChanged) {
                cx.needs_redraw();
            }
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w < 2.0 || b.h < 2.0 {
            return;
        }
        let s = cx.scale_factor();
        let inner = BoundingBox {
            x: b.x + 6.0 * s,
            y: b.y + 5.0 * s,
            w: b.w - 12.0 * s,
            h: b.h - 10.0 * s,
        };
        let (reference, effect) = curves(self.module, &self.params.fx.settings());
        let mut paint = vg::Paint::color(theme::vg(theme::RULE));
        paint.set_line_width(1.2 * s);
        canvas.stroke_path(&path(&reference, inner), &paint);
        paint.set_color(theme::vg(self.color));
        paint.set_line_width(2.0 * s);
        canvas.stroke_path(&path(&effect, inner), &paint);
    }
}

/// The summed kick before (grey) and after (white) the chain. With Clip preview on, the
/// columns where the output (after the Output knob) would pass 0 dBFS are marked red.
pub struct FxOutput {
    params: Arc<KickSurgeonParams>,
    stats: Arc<RenderStats>,
    clip_preview: bool,
}

impl FxOutput {
    pub fn new<L: Lens<Target = bool>>(
        cx: &mut Context,
        params: Arc<KickSurgeonParams>,
        stats: Arc<RenderStats>,
        clip_preview: L,
    ) -> Handle<'_, Self> {
        Self {
            params,
            stats: stats.clone(),
            clip_preview: false,
        }
        .build(cx, |_| {})
        .bind(clip_preview, |handle, on| {
            let on = on.get(&handle);
            handle.modify(|v: &mut FxOutput| v.clip_preview = on);
        })
    }
}

impl View for FxOutput {
    fn element(&self) -> Option<&'static str> {
        Some("fx-output")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::ParametersChanged) {
                cx.needs_redraw();
            }
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w < 2.0 || b.h < 2.0 {
            return;
        }
        let s = cx.scale_factor();
        let preview = self.stats.fx_preview();

        let mut centre = vg::Path::new();
        centre.move_to(b.x, b.y + b.h / 2.0);
        centre.line_to(b.x + b.w, b.y + b.h / 2.0);
        let mut paint = vg::Paint::color(theme::vg(theme::TRACK));
        paint.set_line_width(1.0 * s);
        canvas.stroke_path(&centre, &paint);

        let fill = 0.9;
        if self.clip_preview {
            let gain = self.params.output_gain.value();
            let columns = b.w as usize;
            let x = &preview.after;
            let mut marks = vg::Path::new();
            for c in 0..columns {
                let i0 = c * x.len() / columns.max(1);
                let i1 = ((c + 1) * x.len() / columns.max(1)).min(x.len());
                if x[i0..i1].iter().any(|v| v.abs() * gain > 1.0) {
                    marks.rect(b.x + c as f32, b.y, 1.0, b.h);
                }
            }
            canvas.fill_path(&marks, &vg::Paint::color(theme::vga(theme::PINK, 70)));
        }

        let before = super::draw::min_max_path(&preview.before, b, fill);
        paint.set_color(theme::vg((0x5c, 0x5c, 0x63)));
        paint.set_line_width(1.2 * s);
        canvas.stroke_path(&before, &paint);

        let fx_on = self.params.fx.on.value();
        let after = super::draw::min_max_path(&preview.after, b, fill);
        paint.set_color(if fx_on {
            theme::vg(theme::TEXT)
        } else {
            theme::vga(theme::TEXT, 60)
        });
        paint.set_line_width(1.4 * s);
        canvas.stroke_path(&after, &paint);
    }
}

/// "peak −0.3 dB · −6.8 LUFS" for the chain's output, before the Output knob.
pub fn output_summary(stats: &RenderStats) -> String {
    let p = stats.fx_preview();
    let peak = gain_to_db(p.after_peak);
    if peak < -90.0 {
        "silent".to_string()
    } else {
        format!(
            "peak {} dB · {} LUFS",
            signed_minus(peak),
            signed_minus(p.after_lufs)
        )
    }
}

/// One decimal, with a typographic minus.
fn signed_minus(v: f32) -> String {
    format!("{v:.1}").replace('-', "−")
}
