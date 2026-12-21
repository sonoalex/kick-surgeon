//! Kickforge editor (vizia), following the dark UI mockup: header, three tabs
//! (Kick · Synth · FX), kick display, layer mix and one panel per synth layer.
//!
//! The Kick and Synth tabs are live. The FX chain (M4), presets and the sample library (M5)
//! and drag-out (M6) are drawn dimmed with the milestone that brings them.

use nih_plug::prelude::{util, BoolParam, Editor, Enum, EnumParam, FloatParam, Param};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::widgets::param_base::ParamWidgetBase;
use nih_plug_vizia::widgets::{ParamEvent, ResizeHandle};
use nih_plug_vizia::{assets, create_vizia_editor, ViziaState, ViziaTheming};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::params::LayerSwitches;
use crate::widgets::theme::{self, Rgb};
use crate::widgets::{waveform, Fader, Knob, Logo, Meter, Waveform};
use crate::{KickforgeParams, Shared, LOOP_BPM};

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 800;

const POPPINS_REGULAR: &[u8] = include_bytes!("../assets/fonts/Poppins-Regular.ttf");
const POPPINS_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Poppins-Medium.ttf");

pub(crate) fn default_state() -> Arc<ViziaState> {
    ViziaState::new(|| (WIDTH, HEIGHT))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Data)]
enum Tab {
    Kick,
    Synth,
    Fx,
}

impl Tab {
    fn tagline(self) -> &'static str {
        match self {
            Tab::Kick => "SAMPLE LAYERS · SYNTH + UP TO 12 SLOTS",
            Tab::Synth => "SYNTH LAYERS · RENDERED INTO THE KICK STACK",
            Tab::Fx => "EFFECTS ON THE SUMMED KICK · TOP TO BOTTOM",
        }
    }
}

mod kick_tab;
use kick_tab::Selected;

#[derive(Lens)]
struct UiData {
    params: Arc<KickforgeParams>,
    shared: Arc<Shared>,
    looping: bool,
    tab: Tab,
    /// Kick tab: the row shown in the inspector.
    selected: Selected,
    /// Kick tab: all 12 slots in compact rows.
    show_all: bool,
    /// Kick tab: the last load error or action result.
    message: String,
}

enum UiEvent {
    Hit,
    ToggleLoop,
    SetTab(Tab),
    Select(Selected),
    ToggleShowAll,
    /// Load a file into this slot, or the first free one.
    Load(Option<usize>),
    Remove(usize),
    PhaseAlign,
}

impl Model for UiData {
    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e, _| match e {
            UiEvent::Hit => self.shared.hit.store(true, Ordering::Relaxed),
            UiEvent::ToggleLoop => {
                self.looping = !self.looping;
                self.shared.looping.store(self.looping, Ordering::Relaxed);
            }
            UiEvent::SetTab(tab) => self.tab = *tab,
            UiEvent::Select(s) => self.selected = *s,
            UiEvent::ToggleShowAll => self.show_all = !self.show_all,
            UiEvent::Load(slot) => kick_tab::load_into(cx, self, *slot),
            UiEvent::Remove(slot) => kick_tab::remove(cx, self, *slot),
            UiEvent::PhaseAlign => kick_tab::phase_align(cx, self),
        });
    }
}

pub(crate) fn create(
    params: Arc<KickforgeParams>,
    shared: Arc<Shared>,
    editor_state: Arc<ViziaState>,
) -> Option<Box<dyn Editor>> {
    create_vizia_editor(editor_state, ViziaTheming::Custom, move |cx, _| {
        assets::register_noto_sans_light(cx);
        assets::register_noto_sans_thin(cx);
        cx.add_font_mem(POPPINS_REGULAR);
        cx.add_font_mem(POPPINS_MEDIUM);
        if let Err(err) = cx.add_stylesheet(include_style!("src/editor.css")) {
            nih_plug::nih_error!("Failed to load stylesheet: {err:?}");
        }

        UiData {
            params: params.clone(),
            shared: shared.clone(),
            looping: shared.looping.load(Ordering::Relaxed),
            tab: Tab::Synth,
            selected: Selected::Synth,
            show_all: false,
            message: String::new(),
        }
        .build(cx);

        let params = params.clone();
        VStack::new(cx, move |cx| {
            header(cx);
            tab_bar(cx);
            let params = params.clone();
            Binding::new(cx, UiData::tab, move |cx, tab| match tab.get(cx) {
                Tab::Kick => kick_tab::kick_page(cx, params.clone()),
                Tab::Synth => synth_page(cx, params.clone()),
                Tab::Fx => fx_page(cx),
            });
        })
        .class("root")
        .child_left(Pixels(24.0))
        .child_right(Pixels(24.0))
        .child_top(Pixels(20.0))
        .child_bottom(Pixels(24.0))
        .row_between(Pixels(16.0));

        ResizeHandle::new(cx);
    })
}

// ---------------------------------------------------------------- header

fn header(cx: &mut Context) {
    HStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            Logo::new(cx).width(Pixels(32.0)).height(Pixels(32.0));
            VStack::new(cx, |cx| {
                Label::new(cx, "Kickforge").class("brand");
                Label::new(cx, "OPEN-SOURCE · v0.1").class("meta");
            })
            .height(Auto)
            .row_between(Pixels(0.0));
        })
        .width(Pixels(260.0))
        .col_between(Pixels(12.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        // Preset browser, A/B, randomise and save arrive with presets (M5).
        HStack::new(cx, |cx| {
            Label::new(cx, "‹").class("round").class("unavailable");
            VStack::new(cx, |cx| {
                Label::new(cx, "Default kick").class("preset-name");
                Label::new(cx, "PRESETS · M5").class("meta");
            })
            .class("preset")
            .class("unavailable");
            Label::new(cx, "›").class("round").class("unavailable");
            HStack::new(cx, |cx| {
                Label::new(cx, "A").class("ab").class("on");
                Label::new(cx, "B").class("ab");
            })
            .class("ab-group")
            .class("unavailable");
            Label::new(cx, "Randomise")
                .class("chip-button")
                .class("unavailable");
            Label::new(cx, "Save")
                .class("chip-button")
                .class("unavailable");
        })
        .width(Stretch(1.0))
        .col_between(Pixels(8.0))
        .child_left(Stretch(1.0))
        .child_right(Stretch(1.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        Label::new(cx, "Drag kick to DAW")
            .class("drag-out")
            .class("unavailable")
            .tooltip(|cx| {
                Label::new(cx, "Coming in M6");
            });
    })
    .height(Pixels(48.0))
    .col_between(Pixels(16.0));
}

fn tab_bar(cx: &mut Context) {
    HStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            for (tab, name) in [(Tab::Kick, "Kick"), (Tab::Synth, "Synth"), (Tab::Fx, "FX")] {
                Button::new(
                    cx,
                    move |cx| cx.emit(UiEvent::SetTab(tab)),
                    move |cx| Label::new(cx, name),
                )
                .class("tab")
                .toggle_class("selected", UiData::tab.map(move |t| *t == tab));
            }
        })
        .class("tablist");

        Label::new(cx, UiData::tab.map(|t| t.tagline())).class("meta");

        Element::new(cx).width(Stretch(1.0));

        // Audition controls (not in the mockup: needed to hear the kick without MIDI).
        Button::new(cx, |cx| cx.emit(UiEvent::Hit), |cx| Label::new(cx, "Hit"))
            .class("audition")
            .class("primary")
            .tooltip(|cx| {
                Label::new(cx, "Play one kick");
            });
        Button::new(
            cx,
            |cx| cx.emit(UiEvent::ToggleLoop),
            |cx| Label::new(cx, &format!("Loop {LOOP_BPM:.0} BPM")),
        )
        .class("audition")
        .toggle_class("on", UiData::looping);
    })
    .height(Pixels(36.0))
    .col_between(Pixels(12.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

// ---------------------------------------------------------------- synth tab

fn synth_page(cx: &mut Context, params: Arc<KickforgeParams>) {
    VStack::new(cx, move |cx| {
        let params = params.clone();
        HStack::new(cx, move |cx| {
            display(cx, params.clone());
            layer_mix(cx);
        })
        .height(Pixels(288.0))
        .col_between(Pixels(16.0));

        HStack::new(cx, |cx| {
            click_panel(cx);
            body_panel(cx);
            rumble_panel(cx);
            to_kick_panel(cx);
        })
        .height(Stretch(1.0))
        .col_between(Pixels(12.0));
    })
    .row_between(Pixels(16.0));
}

fn display(cx: &mut Context, params: Arc<KickforgeParams>) {
    VStack::new(cx, move |cx| {
        HStack::new(cx, |cx| {
            Label::new(cx, "Waveform").class("chip").class("on");
            Label::new(cx, "Spectrum")
                .class("chip")
                .class("unavailable");
            Label::new(cx, "Envelopes")
                .class("chip")
                .class("unavailable");
            Element::new(cx).width(Stretch(1.0));
            legend(cx, theme::BLUE, "BODY");
            legend(cx, theme::PURPLE, "RUMBLE");
            legend(cx, theme::PINK, "PITCH ENV");
            Label::new(
                cx,
                UiData::params.map(|p| {
                    let (note, cents) = note_name(p.end_hz.value());
                    format!(
                        "{note}{cents} · {:.1} Hz · {:.0} ms",
                        p.end_hz.value(),
                        waveform::window_seconds(p.decay_ms.value()) * 1000.0
                    )
                }),
            )
            .class("meta");
        })
        .height(Pixels(30.0))
        .col_between(Pixels(6.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        Waveform::new(cx, params.clone(), |cx| cx.emit(UiEvent::Hit))
            .tooltip(|cx| {
                Label::new(cx, "Click to play the kick");
            })
            .width(Stretch(1.0))
            .height(Stretch(1.0));

        // Time axis: 0, then six equal divisions of the window.
        HStack::new(cx, |cx| {
            for i in 0..=6 {
                if i > 0 {
                    Element::new(cx).width(Stretch(1.0));
                }
                Label::new(
                    cx,
                    UiData::params.map(move |p| {
                        let ms =
                            waveform::window_seconds(p.decay_ms.value()) * 1000.0 * i as f32 / 6.0;
                        if i == 0 {
                            "0 ms".to_string()
                        } else {
                            format!("{ms:.0}")
                        }
                    }),
                )
                .class("meta");
            }
        })
        .height(Pixels(16.0));
    })
    .class("panel")
    .width(Stretch(1.0))
    .child_left(Pixels(20.0))
    .child_right(Pixels(20.0))
    .child_top(Pixels(16.0))
    .child_bottom(Pixels(16.0))
    .row_between(Pixels(10.0));
}

fn legend(cx: &mut Context, color: Rgb, text: &str) {
    HStack::new(cx, |cx| {
        Element::new(cx)
            .width(Pixels(14.0))
            .height(Pixels(3.0))
            .background_color(theme::css(color));
        Label::new(cx, text).class("meta");
    })
    .width(Auto)
    .col_between(Pixels(6.0))
    .child_left(Pixels(8.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

fn layer_mix(cx: &mut Context) {
    VStack::new(cx, |cx| {
        Label::new(cx, "LAYER MIX").class("meta");
        HStack::new(cx, |cx| {
            strip(
                cx,
                "Click",
                theme::YELLOW,
                |p| &p.click_level,
                |p| &p.click_switches,
            );
            strip(
                cx,
                "Body",
                theme::BLUE,
                |p| &p.body_level,
                |p| &p.body_switches,
            );
            strip(
                cx,
                "Rumble",
                theme::PURPLE,
                |p| &p.rumble_level,
                |p| &p.rumble_switches,
            );

            Element::new(cx).class("vrule");

            VStack::new(cx, |cx| {
                Label::new(cx, "Out").class("strip-name");
                Meter::new(cx, UiData::shared.map(|s| s.peak()))
                    .width(Pixels(30.0))
                    .height(Pixels(140.0));
                Label::new(
                    cx,
                    UiData::shared.map(|s| {
                        let db = util::gain_to_db(s.peak());
                        if db < -60.0 {
                            "−∞".to_string()
                        } else {
                            format!("{db:.1}")
                        }
                    }),
                )
                .class("meta");
            })
            .class("strip")
            .width(Pixels(56.0));
        })
        .height(Stretch(1.0))
        .col_between(Pixels(8.0));
    })
    .class("panel")
    .width(Pixels(340.0))
    .row_between(Pixels(10.0));
}

type ParamsRef<P> = fn(&Arc<KickforgeParams>) -> &P;

/// One channel of the layer mix: name, level fader, value, mute and solo.
fn strip(
    cx: &mut Context,
    name: &str,
    color: Rgb,
    level: ParamsRef<FloatParam>,
    switches: ParamsRef<LayerSwitches>,
) {
    VStack::new(cx, move |cx| {
        Label::new(cx, name).class("strip-name");
        Fader::new(cx, UiData::params, level, theme::vg(color))
            .width(Pixels(30.0))
            .height(Pixels(140.0));
        Label::new(
            cx,
            ParamWidgetBase::make_lens(UiData::params, level, |p| {
                p.normalized_value_to_string(p.unmodulated_normalized_value(), false)
            }),
        )
        .class("meta");
        HStack::new(cx, move |cx| {
            toggle_button(cx, "M", &format!("Mute {name}"), move |p| &switches(p).mute);
            toggle_button(cx, "S", &format!("Solo {name}"), move |p| &switches(p).solo);
        })
        .width(Auto)
        .height(Auto)
        .col_between(Pixels(4.0));
    })
    .class("strip")
    .toggle_class("off", on_lens(move |p| &switches(p).on).map(|on| !on));
}

/// Lens: is this boolean parameter on?
fn on_lens<F>(param: F) -> impl Lens<Target = bool>
where
    F: Fn(&Arc<KickforgeParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    ParamWidgetBase::make_lens(UiData::params, param, |p| p.value())
}

/// Flips a boolean parameter as one host automation gesture.
fn flip<F>(cx: &mut EventContext, param: F)
where
    F: Fn(&Arc<KickforgeParams>) -> &BoolParam,
{
    let params = UiData::params.get(cx);
    let p = param(&params);
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, !p.value()).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

/// Small round M / S button bound to a boolean parameter.
fn toggle_button<F>(cx: &mut Context, text: &str, tooltip: &str, param: F)
where
    F: Fn(&Arc<KickforgeParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    let tooltip = tooltip.to_string();
    Label::new(cx, text)
        .class("ms")
        .toggle_class("on", on_lens(param))
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| flip(cx, param))
        .tooltip(move |cx| {
            Label::new(cx, &tooltip);
        });
}

/// Panel header: colour dot, name, and the layer's power switch.
fn panel_header<F>(cx: &mut Context, name: &str, color: Rgb, power: F)
where
    F: Fn(&Arc<KickforgeParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    HStack::new(cx, move |cx| {
        Element::new(cx)
            .class("dot")
            .background_color(theme::css(color));
        Label::new(cx, name).class("panel-title");
        Element::new(cx).width(Stretch(1.0));
        HStack::new(cx, move |cx| {
            Element::new(cx)
                .class("power-knob")
                .background_color(on_lens(power).map(move |&on| {
                    if on {
                        theme::css(color)
                    } else {
                        theme::css(theme::TEXT_SOFT)
                    }
                }));
        })
        .class("power")
        .toggle_class("on", on_lens(power))
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| flip(cx, power));
    })
    .height(Pixels(24.0))
    .col_between(Pixels(8.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

fn panel_title(cx: &mut Context, name: &str, color: Rgb, badge: Option<&str>) {
    HStack::new(cx, |cx| {
        Element::new(cx)
            .class("dot")
            .background_color(theme::css(color));
        Label::new(cx, name).class("panel-title");
        Element::new(cx).width(Stretch(1.0));
        if let Some(badge) = badge {
            Label::new(cx, badge).class("badge");
        }
    })
    .height(Pixels(24.0))
    .col_between(Pixels(8.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

/// Segmented control bound to an enum parameter. `extra` adds dimmed options that a later
/// milestone brings (shown, not selectable).
fn enum_segmented<E, F>(cx: &mut Context, param: F, extra: &[(&str, &str)])
where
    E: Enum + PartialEq + 'static,
    F: Fn(&Arc<KickforgeParams>) -> &EnumParam<E> + Copy + Send + Sync + 'static,
{
    HStack::new(cx, |cx| {
        for (i, option) in E::variants().iter().enumerate() {
            Label::new(cx, *option)
                .class("seg")
                .class("choice")
                .toggle_class(
                    "on",
                    ParamWidgetBase::make_lens(UiData::params, param, move |p| {
                        p.value().to_index() == i
                    }),
                )
                .cursor(CursorIcon::Hand)
                .on_press(move |cx| {
                    let params = UiData::params.get(cx);
                    let p = param(&params);
                    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
                    cx.emit(ParamEvent::SetParameter(p, E::from_index(i)).upcast());
                    cx.emit(ParamEvent::EndSetParameter(p).upcast());
                });
        }
        for (option, milestone) in extra {
            let tip = format!("{option}: coming in {milestone}");
            Label::new(cx, *option)
                .class("seg")
                .class("unavailable")
                .tooltip(move |cx| {
                    Label::new(cx, &tip);
                });
        }
    })
    .class("segmented");
}

/// A chip that toggles a boolean parameter, inside a segmented row.
fn toggle_chip<F>(cx: &mut Context, text: &str, param: F)
where
    F: Fn(&Arc<KickforgeParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    Label::new(cx, text)
        .class("seg")
        .class("toggle")
        .toggle_class("on", on_lens(param))
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| flip(cx, param));
}

/// A synth layer panel: header with power switch, then its controls (dimmed when off).
fn layer_panel<F>(
    cx: &mut Context,
    name: &str,
    color: Rgb,
    power: F,
    content: impl FnOnce(&mut Context),
) where
    F: Fn(&Arc<KickforgeParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    VStack::new(cx, |cx| {
        panel_header(cx, name, color, power);
        VStack::new(cx, content)
            .row_between(Pixels(12.0))
            .toggle_class("off", on_lens(power).map(|on| !on));
    })
    .class("panel")
    .width(Stretch(1.0))
    .row_between(Pixels(12.0));
}

fn knob_row(cx: &mut Context, content: impl FnOnce(&mut Context)) {
    HStack::new(cx, content).height(Auto);
}

fn click_panel(cx: &mut Context) {
    let c = theme::YELLOW;
    layer_panel(
        cx,
        "Click",
        c,
        |p| &p.click_switches.on,
        |cx| {
            enum_segmented(cx, |p| &p.click_source, &[("Sample", "M3")]);
            knob_row(cx, |cx| {
                knob(cx, "Tone", |p| &p.click_tone, c);
                knob(cx, "Decay", |p| &p.click_decay_ms, c);
                knob(cx, "Level", |p| &p.click_level, c);
            });
            knob_row(cx, |cx| {
                knob(cx, "Offset", |p| &p.click_offset_ms, c);
                knob(cx, "HP", |p| &p.click_hp, c);
                knob(cx, "Width", |p| &p.click_width, c);
            });
        },
    );
}

fn body_panel(cx: &mut Context) {
    let c = theme::BLUE;
    layer_panel(
        cx,
        "Body",
        c,
        |p| &p.body_switches.on,
        |cx| {
            HStack::new(cx, |cx| {
                enum_segmented(cx, |p| &p.body_wave, &[]);
                toggle_chip(cx, "Key track", |p| &p.key_follow);
            })
            .class("segmented")
            .class("bare");
            knob_row(cx, |cx| {
                knob(cx, "Start", |p| &p.start_hz, c);
                knob(cx, "End", |p| &p.end_hz, c);
                knob(cx, "Sweep", |p| &p.sweep_ms, c);
            });
            knob_row(cx, |cx| {
                knob(cx, "Curve", |p| &p.curve, c);
                knob(cx, "Decay", |p| &p.decay_ms, c);
                knob(cx, "Drive", |p| &p.drive, c);
            });
        },
    );
}

fn rumble_panel(cx: &mut Context) {
    let c = theme::PURPLE;
    layer_panel(
        cx,
        "Rumble",
        c,
        |p| &p.rumble_switches.on,
        |cx| {
            enum_segmented(cx, |p| &p.rumble_space, &[]);
            knob_row(cx, |cx| {
                knob(cx, "Send", |p| &p.rumble_send, c);
                knob(cx, "Decay", |p| &p.rumble_decay_s, c);
                knob(cx, "Drive", |p| &p.rumble_drive, c);
            });
            knob_row(cx, |cx| {
                knob(cx, "Low-pass", |p| &p.rumble_lowpass, c);
                knob(cx, "Duck", |p| &p.rumble_duck, c);
                knob(cx, "Release", |p| &p.rumble_release_ms, c);
            });
        },
    );
}

fn to_kick_panel(cx: &mut Context) {
    let c = theme::PINK;
    layer_panel(
        cx,
        "To Kick",
        c,
        |p| &p.to_kick_on,
        |cx| {
            enum_segmented(cx, |p| &p.to_kick_mode, &[]);
            knob_row(cx, |cx| {
                knob(cx, "Level", |p| &p.to_kick_level, c);
                knob(cx, "Tilt", |p| &p.to_kick_tilt, c);
                knob(cx, "Low cut", |p| &p.to_kick_low_cut, c);
            });
            knob_row(cx, |cx| {
                knob(cx, "Width", |p| &p.to_kick_width, c);
                Element::new(cx).width(Stretch(1.0));
                Element::new(cx).width(Stretch(1.0));
            });
        },
    );
}

// ---------------------------------------------------------------- kick and FX tabs

fn fx_page(cx: &mut Context) {
    HStack::new(cx, |cx| {
        VStack::new(cx, |cx| {
            panel_title(cx, "Chain", theme::CYAN, Some("M4"));
            Label::new(
                cx,
                "Effect modules on the summed kick, in processing order: drag to reorder, add \
                 modules, switch each on or off. Each card shows a curve of what it does and \
                 four knobs. Clip preview plays the kick as it will export.",
            )
            .class("soon-text");
        })
        .class("panel")
        .class("unavailable")
        .width(Stretch(1.0))
        .row_between(Pixels(12.0));

        VStack::new(cx, |cx| {
            panel_title(cx, "Output", theme::TEXT, None);
            HStack::new(cx, |cx| {
                knob(cx, "Output", |p| &p.output_gain, theme::TEXT_SOFT);
                knob(cx, "Velocity", |p| &p.velocity_sens, theme::CYAN);
            })
            .height(Auto);
            HStack::new(cx, |cx| {
                Meter::new(cx, UiData::shared.map(|s| s.peak()))
                    .width(Pixels(30.0))
                    .height(Pixels(180.0));
            })
            .height(Auto)
            .child_left(Stretch(1.0))
            .child_right(Stretch(1.0));
            Label::new(
                cx,
                "Drag knobs up or down · Shift for fine · double-click to reset",
            )
            .class("soon-text");
        })
        .class("panel")
        .width(Pixels(340.0))
        .row_between(Pixels(16.0));
    })
    .col_between(Pixels(16.0));
}

// ---------------------------------------------------------------- helpers

/// A knob with its name and current value underneath.
fn knob<P, F>(cx: &mut Context, name: &str, param: F, color: Rgb)
where
    P: Param + 'static,
    F: Fn(&Arc<KickforgeParams>) -> &P + Copy + 'static,
{
    VStack::new(cx, |cx| {
        Knob::new(cx, UiData::params, param, theme::vg(color))
            .width(Pixels(50.0))
            .height(Pixels(50.0));
        Label::new(cx, name).class("knob-name");
        Label::new(
            cx,
            ParamWidgetBase::make_lens(UiData::params, param, |p| {
                p.normalized_value_to_string(p.unmodulated_normalized_value(), true)
            }),
        )
        .class("knob-value");
    })
    .width(Stretch(1.0))
    .height(Auto)
    .row_between(Pixels(2.0))
    .child_left(Stretch(1.0))
    .child_right(Stretch(1.0));
}

/// Note name and cents offset for a frequency, e.g. ("F1", " +3¢").
fn note_name(hz: f32) -> (String, String) {
    const NAMES: [&str; 12] = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ];
    let midi = 69.0 + 12.0 * (hz / 440.0).log2();
    let nearest = midi.round();
    let cents = ((midi - nearest) * 100.0).round() as i32;
    let n = nearest as i32;
    let name = format!(
        "{}{}",
        NAMES[n.rem_euclid(12) as usize],
        n.div_euclid(12) - 1
    );
    let cents = if cents == 0 {
        String::new()
    } else {
        format!(" {cents:+}¢")
    };
    (name, cents)
}

#[cfg(test)]
mod tests {
    use super::note_name;

    #[test]
    fn note_names() {
        assert_eq!(note_name(440.0).0, "A4");
        assert_eq!(note_name(43.65).0, "F1");
        assert_eq!(note_name(43.65).1, "");
        assert_eq!(note_name(32.70).0, "C1");
    }
}
