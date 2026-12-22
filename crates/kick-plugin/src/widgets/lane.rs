//! Kick-tab timeline lane for one sample slot: the layer as rendered (placement, trim, fades,
//! pitch, filters), with its region and fade curves.
//!
//! Mouse: drag the middle to move the layer, the left edge to trim its start, the right edge
//! to change its length. Shift for fine moves. A click also selects the slot.

use kick_core::sampler::add_sample_layer;
use nih_plug::prelude::Param;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::{ParamEvent, RawParamEvent};
use std::sync::Arc;

use super::theme::{self, Rgb};
use crate::KickSurgeonParams;

/// Sample rate of the lane preview render.
const PREVIEW_SR: f32 = 8_000.0;
/// Pixels from an edge that grab the edge instead of the whole layer.
const EDGE_GRAB_PX: f32 = 7.0;
/// Shortest layer the edges can make, in ms.
const MIN_LENGTH_MS: f32 = 5.0;

/// Length of the Kick tab's timeline, in seconds: at least 600 ms, longer when a layer ends
/// later (rounded up to 100 ms, at most 3 s).
pub fn timeline_seconds(params: &KickSurgeonParams) -> f32 {
    let patch = params.patch();
    let end = patch.slots.iter().map(|s| s.end_s()).fold(0.0f32, f32::max);
    ((end * 10.0).ceil() / 10.0).clamp(0.6, 3.0)
}

#[derive(Clone, Copy)]
enum Grab {
    Move,
    TrimStart,
    Length,
}

struct Drag {
    grab: Grab,
    x0: f32,
    start0: f32,
    trim0: f32,
    length0: f32,
    speed: f32,
    /// Timeline length when the drag began (kept fixed while dragging).
    window_ms: f32,
}

pub struct Lane {
    params: Arc<KickSurgeonParams>,
    slot: usize,
    color: Rgb,
    drag: Option<Drag>,
    on_select: Box<dyn Fn(&mut EventContext)>,
}

impl Lane {
    pub fn new(
        cx: &mut Context,
        params: Arc<KickSurgeonParams>,
        slot: usize,
        color: Rgb,
        on_select: impl Fn(&mut EventContext) + 'static,
    ) -> Handle<'_, Self> {
        Self {
            params,
            slot,
            color,
            drag: None,
            on_select: Box::new(on_select),
        }
        .build(cx, |_| {})
    }

    /// Region of the layer in pixels: (left x, right x), relative to the lane.
    fn region_px(&self, width: f32, window_ms: f32) -> (f32, f32) {
        let p = &self.params.slots[self.slot];
        let patch = self.params.patch();
        let end_ms = patch.slots[self.slot].end_s() * 1000.0;
        let x = |ms: f32| ms / window_ms * width;
        (x(p.start_ms.value()), x(end_ms))
    }

    fn set(cx: &mut EventContext, param: &impl Param<Plain = f32>, value: f32) {
        cx.emit(ParamEvent::SetParameter(param, value).upcast());
    }
}

impl View for Lane {
    fn element(&self) -> Option<&'static str> {
        Some("kick-lane")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::ParametersChanged) {
                cx.needs_redraw();
            }
        });
        event.map(|e: &WindowEvent, meta| match e {
            WindowEvent::MouseDown(MouseButton::Left) => {
                (self.on_select)(cx);
                let b = cx.bounds();
                let window_ms = timeline_seconds(&self.params) * 1000.0;
                let x = cx.mouse().cursorx - b.x;
                let (left, right) = self.region_px(b.w, window_ms);
                let grab = if (x - right).abs() <= EDGE_GRAB_PX * cx.scale_factor() {
                    Grab::Length
                } else if (x - left).abs() <= EDGE_GRAB_PX * cx.scale_factor() {
                    Grab::TrimStart
                } else {
                    Grab::Move
                };
                let p = &self.params.slots[self.slot];
                let params = self.params.clone();
                let p2 = &params.slots[self.slot];
                cx.emit(ParamEvent::BeginSetParameter(&p2.start_ms).upcast());
                cx.emit(ParamEvent::BeginSetParameter(&p2.trim_ms).upcast());
                cx.emit(ParamEvent::BeginSetParameter(&p2.length_ms).upcast());
                self.drag = Some(Drag {
                    grab,
                    x0: cx.mouse().cursorx,
                    start0: p.start_ms.value(),
                    trim0: p.trim_ms.value(),
                    length0: p.length_ms.value(),
                    speed: 2f32.powf(p.pitch_st.value() / 12.0),
                    window_ms,
                });
                cx.capture();
                cx.set_active(true);
                meta.consume();
            }
            WindowEvent::MouseMove(x, _) => {
                if let Some(d) = &self.drag {
                    let b = cx.bounds();
                    let fine = if cx.modifiers().contains(Modifiers::SHIFT) {
                        0.1
                    } else {
                        1.0
                    };
                    let dms = (x - d.x0) / b.w.max(1.0) * d.window_ms * fine;
                    let params = self.params.clone();
                    let p = &params.slots[self.slot];
                    match d.grab {
                        Grab::Move => Self::set(cx, &p.start_ms, (d.start0 + dms).max(0.0)),
                        Grab::Length => {
                            Self::set(cx, &p.length_ms, (d.length0 + dms).max(MIN_LENGTH_MS))
                        }
                        Grab::TrimStart => {
                            // The left edge moves; the audio under the rest stays in place.
                            let dms = dms
                                .max(-d.start0)
                                .max(-d.trim0 / d.speed)
                                .min(d.length0 - MIN_LENGTH_MS);
                            Self::set(cx, &p.start_ms, d.start0 + dms);
                            Self::set(cx, &p.trim_ms, d.trim0 + dms * d.speed);
                            Self::set(cx, &p.length_ms, d.length0 - dms);
                        }
                    }
                }
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag.take().is_some() {
                    let params = self.params.clone();
                    let p = &params.slots[self.slot];
                    cx.emit(ParamEvent::EndSetParameter(&p.start_ms).upcast());
                    cx.emit(ParamEvent::EndSetParameter(&p.trim_ms).upcast());
                    cx.emit(ParamEvent::EndSetParameter(&p.length_ms).upcast());
                    cx.release();
                    cx.set_active(false);
                    meta.consume();
                }
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left) => {
                // Back to the start of the timeline.
                let params = self.params.clone();
                let p = &params.slots[self.slot];
                cx.emit(ParamEvent::BeginSetParameter(&p.start_ms).upcast());
                Self::set(cx, &p.start_ms, 0.0);
                cx.emit(ParamEvent::EndSetParameter(&p.start_ms).upcast());
            }
            _ => {}
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w < 2.0 || b.h < 2.0 {
            return;
        }
        let s = cx.scale_factor();
        let window = self
            .drag
            .as_ref()
            .map(|d| d.window_ms * 0.001)
            .unwrap_or_else(|| timeline_seconds(&self.params));
        let patch = self.params.patch();
        let slot = &patch.slots[self.slot];
        let muted = !patch.slot_audible(self.slot);
        let alpha = |a: u8| if muted { a / 3 } else { a };

        // Grid every 100 ms.
        let mut grid = vg::Path::new();
        let steps = (window * 10.0).round() as usize;
        for i in 1..steps {
            let x = b.x + b.w * i as f32 / steps as f32;
            grid.move_to(x, b.y);
            grid.line_to(x, b.y + b.h);
        }
        let mut paint = vg::Paint::color(theme::vg(theme::TRACK));
        paint.set_line_width(1.0 * s);
        canvas.stroke_path(&grid, &paint);

        let Some(sample) = &slot.sample else {
            return;
        };
        let x_of = |sec: f32| b.x + sec / window * b.w;
        let start = slot.settings.start_s;
        let len = slot.settings.sounding_s(sample.seconds());
        let (x0, x1) = (x_of(start), x_of(start + len));

        // Region.
        let mut region = vg::Path::new();
        region.rect(x0, b.y, (x1 - x0).max(1.0), b.h);
        canvas.fill_path(
            &region,
            &vg::Paint::color(theme::vga(self.color, alpha(40))),
        );

        // Centre line.
        let mid = b.y + b.h / 2.0;
        let mut centre = vg::Path::new();
        centre.move_to(b.x, mid);
        centre.line_to(b.x + b.w, mid);
        paint.set_color(theme::vg(theme::RULE));
        canvas.stroke_path(&centre, &paint);

        // The layer as rendered.
        let n = (window * PREVIEW_SR) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        add_sample_layer(slot, PREVIEW_SR, 1.0, &mut l, &mut r);
        let mono: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect();
        let wave = super::draw::min_max_path(&mono, b, 0.9);
        paint.set_color(theme::vga(self.color, alpha(255)));
        paint.set_line_width(1.2 * s);
        canvas.stroke_path(&wave, &paint);

        // Fade curves.
        let st = &slot.settings;
        let mut fades = vg::Path::new();
        let curve_y = |g: f32| b.y + b.h - 2.0 * s - g * (b.h - 4.0 * s);
        if st.fade_in_s > 0.0 {
            for i in 0..=24 {
                let u = i as f32 / 24.0;
                let x = x_of(start + u * st.fade_in_s.min(len));
                let y = curve_y(st.fade_in_curve.gain(u));
                if i == 0 {
                    fades.move_to(x, y);
                } else {
                    fades.line_to(x, y);
                }
            }
        }
        let fade_out = st.fade_out_s.min(len);
        if fade_out > 0.0 {
            for i in 0..=24 {
                let u = i as f32 / 24.0;
                let x = x_of(start + len - fade_out + u * fade_out);
                let y = curve_y(st.fade_out_curve.gain(1.0 - u));
                if i == 0 {
                    fades.move_to(x, y);
                } else {
                    fades.line_to(x, y);
                }
            }
        }
        paint.set_color(theme::vga(theme::TEXT, alpha(200)));
        paint.set_line_width(1.2 * s);
        canvas.stroke_path(&fades, &paint);

        // Edges (the grab handles).
        let mut edges = vg::Path::new();
        edges.move_to(x0, b.y);
        edges.line_to(x0, b.y + b.h);
        edges.move_to(x1, b.y);
        edges.line_to(x1, b.y + b.h);
        paint.set_color(theme::vga(self.color, alpha(255)));
        paint.set_line_width(3.0 * s);
        canvas.stroke_path(&edges, &paint);
    }
}
