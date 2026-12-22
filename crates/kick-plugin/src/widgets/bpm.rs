//! The preview loop's tempo: a number you drag up and down (Shift for fine), scroll, or
//! double-click back to the default. Like a knob, without the knob.

use nih_plug_vizia::vizia::prelude::*;

/// Tempo range of the preview loop.
pub const MIN_BPM: f32 = 60.0;
pub const MAX_BPM: f32 = 200.0;
/// Pixels of vertical drag per BPM (10x more with Shift).
const PX_PER_BPM: f32 = 3.0;

/// Called with the new tempo.
type OnChange = Box<dyn Fn(&mut EventContext, f32)>;

pub struct BpmField {
    on_change: OnChange,
    default: f32,
    /// While dragging: the cursor's y and the tempo when the drag started.
    drag: Option<(f32, f32)>,
    /// The tempo shown, kept in sync from the lens.
    value: f32,
}

impl BpmField {
    pub fn new<L: Lens<Target = f32>>(
        cx: &mut Context,
        lens: L,
        default: f32,
        on_change: impl Fn(&mut EventContext, f32) + 'static,
    ) -> Handle<'_, Self> {
        let value = lens.get(cx);
        Self {
            on_change: Box::new(on_change),
            default,
            drag: None,
            value,
        }
        .build(cx, move |cx| {
            Label::new(cx, lens.map(|b| format!("{b:.0} BPM"))).hoverable(false);
            // Keep `value` current when the tempo changes from elsewhere.
            Binding::new(cx, lens, |cx, l| {
                let v = l.get(cx);
                cx.emit(BpmSync(v));
            });
        })
    }

    fn set(&mut self, cx: &mut EventContext, bpm: f32) {
        let bpm = bpm.round().clamp(MIN_BPM, MAX_BPM);
        if bpm != self.value {
            self.value = bpm;
            (self.on_change)(cx, bpm);
        }
    }
}

struct BpmSync(f32);

impl View for BpmField {
    fn element(&self) -> Option<&'static str> {
        Some("bpm-field")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &BpmSync, meta| {
            self.value = e.0;
            meta.consume();
        });
        event.map(|e: &WindowEvent, meta| match e {
            WindowEvent::MouseDown(MouseButton::Left) => {
                self.drag = Some((cx.mouse().cursory, self.value));
                cx.capture();
                cx.set_active(true);
                meta.consume();
            }
            WindowEvent::MouseMove(_, y) => {
                if let Some((y0, v0)) = self.drag {
                    let fine = if cx.modifiers().contains(Modifiers::SHIFT) {
                        10.0
                    } else {
                        1.0
                    };
                    let px = PX_PER_BPM * fine * cx.scale_factor();
                    self.set(cx, v0 + (y0 - y) / px);
                }
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag.take().is_some() {
                    cx.release();
                    cx.set_active(false);
                    meta.consume();
                }
            }
            WindowEvent::MouseScroll(_, y) => {
                let step = if *y > 0.0 { 1.0 } else { -1.0 };
                self.set(cx, self.value + step);
                meta.consume();
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left) => {
                let default = self.default;
                self.set(cx, default);
                meta.consume();
            }
            _ => {}
        });
    }
}
