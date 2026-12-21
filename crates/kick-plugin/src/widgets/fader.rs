//! Vertical fader bound to a nih-plug parameter (layer mix strips).
//!
//! Click or drag to set, Shift for fine control, double-click (or Cmd+click) to reset,
//! scroll to nudge.

use nih_plug::prelude::Param;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::param_base::ParamWidgetBase;
use nih_plug_vizia::widgets::RawParamEvent;

use super::theme;

const TRACK_WIDTH: f32 = 8.0;
const THUMB_W: f32 = 26.0;
const THUMB_H: f32 = 10.0;
const FINE_FACTOR: f32 = 8.0;

struct Drag {
    start_y: f32,
    start_value: f32,
    fine: bool,
}

pub struct Fader {
    param_base: ParamWidgetBase,
    color: vg::Color,
    drag: Option<Drag>,
}

impl Fader {
    pub fn new<L, Params, P, FMap>(
        cx: &mut Context,
        params: L,
        params_to_param: FMap,
        color: vg::Color,
    ) -> Handle<'_, Self>
    where
        L: Lens<Target = Params> + Clone,
        Params: 'static,
        P: Param + 'static,
        FMap: Fn(&Params) -> &P + Copy + 'static,
    {
        Self {
            param_base: ParamWidgetBase::new(cx, params, params_to_param),
            color,
            drag: None,
        }
        .build(cx, |_| {})
        .cursor(CursorIcon::NsResize)
    }

    /// Usable travel of the thumb, in physical pixels.
    fn travel(cx: &EventContext) -> (f32, f32) {
        let b = cx.bounds();
        let pad = THUMB_H / 2.0 * cx.scale_factor();
        (b.y + pad, (b.h - 2.0 * pad).max(1.0))
    }

    fn value_at(cx: &EventContext, y: f32) -> f32 {
        let (top, height) = Self::travel(cx);
        1.0 - (y - top) / height
    }

    fn set_value(&self, cx: &mut EventContext, value: f32) {
        self.param_base
            .set_normalized_value(cx, value.clamp(0.0, 1.0));
        cx.needs_redraw();
    }

    fn reset(&self, cx: &mut EventContext) {
        self.param_base.begin_set_parameter(cx);
        self.set_value(cx, self.param_base.default_normalized_value());
        self.param_base.end_set_parameter(cx);
    }
}

impl View for Fader {
    fn element(&self) -> Option<&'static str> {
        Some("kick-fader")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::ParametersChanged) {
                cx.needs_redraw();
            }
        });

        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left)
            | WindowEvent::MouseTripleClick(MouseButton::Left) => {
                if cx.modifiers().contains(Modifiers::LOGO)
                    || cx.modifiers().contains(Modifiers::CTRL)
                {
                    self.reset(cx);
                } else {
                    let fine = cx.modifiers().contains(Modifiers::SHIFT);
                    let y = cx.mouse().cursory;
                    self.param_base.begin_set_parameter(cx);
                    if !fine {
                        // Jump to the click, like a hardware fader cap being grabbed.
                        let v = Self::value_at(cx, y);
                        self.set_value(cx, v);
                    }
                    self.drag = Some(Drag {
                        start_y: y,
                        start_value: self.param_base.unmodulated_normalized_value(),
                        fine,
                    });
                    cx.capture();
                    cx.focus();
                    cx.set_active(true);
                }
                meta.consume();
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left) => {
                if self.drag.take().is_some() {
                    cx.release();
                    cx.set_active(false);
                    self.param_base.end_set_parameter(cx);
                }
                self.reset(cx);
                meta.consume();
            }
            WindowEvent::MouseMove(_, y) => {
                let fine_now = cx.modifiers().contains(Modifiers::SHIFT);
                let current = self.param_base.unmodulated_normalized_value();
                let (_, height) = Self::travel(cx);
                if let Some(drag) = &mut self.drag {
                    if drag.fine != fine_now {
                        *drag = Drag {
                            start_y: *y,
                            start_value: current,
                            fine: fine_now,
                        };
                    }
                    let range = height * if drag.fine { FINE_FACTOR } else { 1.0 };
                    let value = drag.start_value + (drag.start_y - *y) / range;
                    self.set_value(cx, value);
                }
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag.take().is_some() {
                    cx.release();
                    cx.set_active(false);
                    self.param_base.end_set_parameter(cx);
                    meta.consume();
                }
            }
            WindowEvent::MouseScroll(_, dy) => {
                let step = if cx.modifiers().contains(Modifiers::SHIFT) {
                    0.002
                } else {
                    0.02
                };
                let value = self.param_base.unmodulated_normalized_value() + dy.signum() * step;
                self.param_base.begin_set_parameter(cx);
                self.set_value(cx, value);
                self.param_base.end_set_parameter(cx);
                meta.consume();
            }
            _ => {}
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w == 0.0 || b.h == 0.0 {
            return;
        }
        let s = cx.scale_factor();
        let value = self.param_base.unmodulated_normalized_value();
        let x = b.x + b.w / 2.0;
        let tw = TRACK_WIDTH * s;
        let pad = THUMB_H / 2.0 * s;
        let top = b.y + pad;
        let height = (b.h - 2.0 * pad).max(1.0);
        let thumb_y = top + height * (1.0 - value);

        let mut track = vg::Path::new();
        track.rounded_rect(x - tw / 2.0, top, tw, height, tw / 2.0);
        canvas.fill_path(&track, &vg::Paint::color(theme::vg(theme::RAISED)));

        if value > 0.002 {
            let mut fill = vg::Path::new();
            fill.rounded_rect(x - tw / 2.0, thumb_y, tw, top + height - thumb_y, tw / 2.0);
            canvas.fill_path(&fill, &vg::Paint::color(self.color));
        }

        let (w, h) = (THUMB_W * s, THUMB_H * s);
        let mut thumb = vg::Path::new();
        thumb.rounded_rect(x - w / 2.0, thumb_y - h / 2.0, w, h, h / 2.0);
        canvas.fill_path(&thumb, &vg::Paint::color(theme::vg(theme::TEXT)));
    }
}
