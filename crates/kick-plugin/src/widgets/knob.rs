//! Rotary knob bound to a nih-plug parameter.
//!
//! Drag up/down to change, hold Shift for fine control, double-click (or Cmd+click) to reset,
//! scroll to nudge. Every change is wrapped in a begin/end gesture so hosts record automation.

use nih_plug::prelude::Param;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::param_base::ParamWidgetBase;
use nih_plug_vizia::widgets::RawParamEvent;
use std::f32::consts::PI;

use super::theme;

/// Pixels of vertical drag for the full range.
const DRAG_RANGE_PX: f32 = 220.0;
/// Shift-drag is this many times finer.
const FINE_FACTOR: f32 = 8.0;
/// The arc runs from 7:30 to 4:30, like a hardware knob.
const START_ANGLE: f32 = 0.75 * PI;
const SWEEP_ANGLE: f32 = 1.5 * PI;

struct Drag {
    start_y: f32,
    start_value: f32,
    fine: bool,
}

pub struct Knob {
    param_base: ParamWidgetBase,
    color: vg::Color,
    drag: Option<Drag>,
}

impl Knob {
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

impl View for Knob {
    fn element(&self) -> Option<&'static str> {
        Some("kick-knob")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        // Host automation, preset loads, etc.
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
                    self.param_base.begin_set_parameter(cx);
                    self.drag = Some(Drag {
                        start_y: cx.mouse().cursory,
                        start_value: self.param_base.unmodulated_normalized_value(),
                        fine: cx.modifiers().contains(Modifiers::SHIFT),
                    });
                    cx.capture();
                    cx.focus();
                    cx.set_active(true);
                }
                meta.consume();
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left) => {
                // The first click of the double click started a drag; finish it before resetting.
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
                if let Some(drag) = &mut self.drag {
                    // Re-anchor when Shift is pressed or released so the knob does not jump.
                    if drag.fine != fine_now {
                        *drag = Drag {
                            start_y: *y,
                            start_value: current,
                            fine: fine_now,
                        };
                    }
                    let range = DRAG_RANGE_PX
                        * cx.scale_factor()
                        * if drag.fine { FINE_FACTOR } else { 1.0 };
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
        let (x, y) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        let ring_width = 5.0 * s;
        let r = b.w.min(b.h) / 2.0 - ring_width / 2.0 - 1.0 * s;
        let value = self.param_base.unmodulated_normalized_value();

        let mut ring = vg::Paint::color(theme::vg(theme::TRACK));
        ring.set_line_width(ring_width);
        ring.set_line_cap(vg::LineCap::Round);

        let mut track = vg::Path::new();
        track.arc(
            x,
            y,
            r,
            START_ANGLE,
            START_ANGLE + SWEEP_ANGLE,
            vg::Solidity::Hole,
        );
        canvas.stroke_path(&track, &ring);

        if value > 0.002 {
            let mut arc = vg::Path::new();
            arc.arc(
                x,
                y,
                r,
                START_ANGLE,
                START_ANGLE + SWEEP_ANGLE * value,
                vg::Solidity::Hole,
            );
            ring.set_color(self.color);
            canvas.stroke_path(&arc, &ring);
        }

        let mut cap = vg::Path::new();
        cap.circle(x, y, r * 0.6);
        canvas.fill_path(&cap, &vg::Paint::color(theme::vg(theme::KNOB_CAP)));

        let angle = START_ANGLE + SWEEP_ANGLE * value;
        let mut pointer = vg::Path::new();
        pointer.move_to(x + angle.cos() * r * 0.12, y + angle.sin() * r * 0.12);
        pointer.line_to(x + angle.cos() * r * 0.48, y + angle.sin() * r * 0.48);
        let mut pointer_paint = vg::Paint::color(vg::Color::white());
        pointer_paint.set_line_width(2.0 * s);
        pointer_paint.set_line_cap(vg::LineCap::Round);
        canvas.stroke_path(&pointer, &pointer_paint);
    }
}
