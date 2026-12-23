//! FX tab: the chain bar, one card per place in the chain (curve and four knobs), and the
//! kick before and after the chain.
//!
//! Reorder by dragging a chain chip or a card's title bar onto another chip or card (the
//! module takes that place), or with the card's ‹ › buttons.

use kick_core::{Module, CHAIN_LEN};
use nih_plug::prelude::{BoolParam, EnumParam, Param};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::widgets::param_base::ParamWidgetBase;
use nih_plug_vizia::widgets::ParamEvent;
use std::sync::Arc;

use super::{flip, knob, on_lens, UiData, UiEvent};
use crate::fx_params::{FxQuality, FxSlot, Oversample};
use crate::widgets::fx_views::{output_summary, FxCurve, FxOutput};
use crate::widgets::theme::{self, Rgb};
use crate::widgets::Meter;
use crate::KickSurgeonParams;

pub fn module_color(m: Module) -> Rgb {
    match m {
        Module::Drive => theme::PINK,
        Module::Eq => theme::BLUE,
        Module::Transient => theme::YELLOW,
        Module::Filter => theme::CYAN,
        Module::Glue => theme::PURPLE,
        Module::Clipper => theme::GREEN,
        Module::Limiter => theme::ORANGE,
    }
}

/// What sits at each place, as the parameters say (duplicates removed).
fn order(params: &KickSurgeonParams) -> [Option<Module>; CHAIN_LEN] {
    params.fx.order()
}

/// One number for the chain order, so a binding rebuilds the page when it changes.
fn order_signature(params: &Arc<KickSurgeonParams>) -> u32 {
    order(params)
        .iter()
        .fold(0, |acc, m| acc * 8 + m.map_or(0, |m| m.index() as u32 + 1))
}

/// Module switch as a parameter lens target.
fn power(m: Module) -> impl Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync {
    move |p| p.fx.module_on(m)
}

// ---------------------------------------------------------------- chain edits

fn set_place(cx: &mut EventContext, params: &KickSurgeonParams, place: usize, m: Option<Module>) {
    let p: &EnumParam<FxSlot> = params.fx.order_param(place);
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, FxSlot::from_module(m)).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

/// Writes a new order, touching only the places that change.
fn write_order(
    cx: &mut EventContext,
    params: &KickSurgeonParams,
    new: [Option<Module>; CHAIN_LEN],
) {
    let old = order(params);
    for i in 0..CHAIN_LEN {
        // Also rewrite places whose raw value is a duplicate (shown as empty).
        let raw = params.fx.order_param(i).value().module();
        if new[i] != old[i] || raw != new[i] {
            set_place(cx, params, i, new[i]);
        }
    }
}

type Order = [Option<Module>; CHAIN_LEN];

/// The modules in order, with the empty places at the end.
fn packed(order: &Order) -> Vec<Module> {
    order.iter().flatten().copied().collect()
}

fn unpacked(modules: &[Module]) -> Order {
    std::array::from_fn(|k| modules.get(k).copied())
}

/// The order with the module at `place` one step earlier (`-1`) or later (`+1`).
fn moved(order: &Order, place: usize, dir: i32) -> Order {
    let mut modules = packed(order);
    let Some(i) = order[place].and_then(|m| modules.iter().position(|&x| x == m)) else {
        return *order;
    };
    let j = i as i32 + dir;
    if j >= 0 && (j as usize) < modules.len() {
        modules.swap(i, j as usize);
    }
    unpacked(&modules)
}

/// The order with `m` taken out and put at `place` (where the module there was; at the end
/// if `place` is empty).
fn dropped(order: &Order, m: Module, place: usize) -> Order {
    let mut modules = packed(order);
    let Some(from) = modules.iter().position(|&x| x == m) else {
        return *order;
    };
    let to = order
        .get(place)
        .copied()
        .flatten()
        .and_then(|target| modules.iter().position(|&x| x == target))
        .unwrap_or(modules.len() - 1);
    let m = modules.remove(from);
    modules.insert(to.min(modules.len()), m);
    unpacked(&modules)
}

/// The order without the module at `place`.
fn removed(order: &Order, place: usize) -> Order {
    let mut o = *order;
    o[place] = None;
    unpacked(&packed(&o))
}

/// The order with `m` at the end (unchanged if it is already in).
fn added(order: &Order, m: Module) -> Order {
    let mut modules = packed(order);
    if !modules.contains(&m) && modules.len() < CHAIN_LEN {
        modules.push(m);
    }
    unpacked(&modules)
}

/// Moves the module at `place` one place left (`-1`) or right (`+1`).
pub fn move_module(cx: &mut EventContext, data: &UiData, place: usize, dir: i32) {
    let params = data.params.clone();
    write_order(cx, &params, moved(&order(&params), place, dir));
}

/// Drops the dragged module at `place`.
pub fn drop_module(cx: &mut EventContext, data: &mut UiData, place: usize) {
    if let Some(m) = data.fx_drag.take() {
        let params = data.params.clone();
        write_order(cx, &params, dropped(&order(&params), m, place));
    }
}

/// Steps the chain's oversampling: Per module, 1x, 2x, 4x, 8x, Per module...
pub fn cycle_quality(cx: &mut EventContext, data: &UiData) {
    let p = &data.params.fx.quality;
    let next: FxQuality = p.value().next();
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, next).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

/// The chain sets the oversampling: the modules' own settings are not used.
fn chain_sets_oversampling(p: &Arc<KickSurgeonParams>) -> bool {
    p.fx.quality.value().factor().is_some()
}

/// Steps the Drive module's oversampling: 1x, 2x, 4x, 8x, 1x...
pub fn cycle_drive_oversample(cx: &mut EventContext, data: &UiData) {
    let p = &data.params.fx.drive_oversample;
    let next: Oversample = p.value().next();
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, next).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

/// Makes a view a drop target for a dragged module: it takes `place`.
fn drop_target<V: View>(handle: Handle<'_, V>, place: usize) -> Handle<'_, V> {
    handle
        .toggle_class("drop-target", UiData::fx_drag.map(|d| d.is_some()))
        .on_mouse_up(move |cx, button| {
            if button == MouseButton::Left {
                cx.emit(UiEvent::FxDrop(place));
            }
        })
}

/// Takes the module at `place` out of the chain (its settings are kept).
pub fn remove_module(cx: &mut EventContext, data: &UiData, place: usize) {
    let params = data.params.clone();
    write_order(cx, &params, removed(&order(&params), place));
}

/// Puts a module at the end of the chain, switched on.
pub fn add_module(cx: &mut EventContext, data: &mut UiData, m: Module) {
    let params = data.params.clone();
    write_order(cx, &params, added(&order(&params), m));
    if !params.fx.module_on(m).value() {
        flip(cx, power(m));
    }
    data.fx_adding = false;
}

// ---------------------------------------------------------------- layout

pub fn fx_page(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    VStack::new(cx, move |cx| {
        let p = params.clone();
        Binding::new(cx, UiData::params.map(order_signature), move |cx, _| {
            chain_bar(cx, p.clone());
            cards(cx, p.clone());
        });
        output_bar(cx, params.clone());
    })
    .row_between(Pixels(12.0));
}

fn chain_bar(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    let o = order(&params);
    HStack::new(cx, move |cx| {
        Label::new(cx, "CHAIN").class("meta");
        HStack::new(cx, move |cx| {
            for (n, m) in o.iter().flatten().enumerate() {
                let m = *m;
                if n > 0 {
                    Label::new(cx, "→").class("chain-arrow");
                }
                // Packed order: the n-th chip is at place n.
                let chip = HStack::new(cx, move |cx| {
                    Element::new(cx)
                        .class("dot")
                        .background_color(theme::css(module_color(m)));
                    Label::new(cx, m.name());
                })
                .class("chain-chip")
                .toggle_class("off", on_lens(power(m)).map(|on| !on))
                .toggle_class("dragging", UiData::fx_drag.map(move |d| *d == Some(m)))
                .cursor(CursorIcon::Hand)
                .on_press(move |cx| flip(cx, power(m)))
                .on_mouse_down(move |cx, button| {
                    if button == MouseButton::Left {
                        cx.emit(UiEvent::FxDragStart(m));
                    }
                })
                .tooltip(|cx| {
                    Label::new(cx, "Click to switch on or off · drag to reorder");
                });
                drop_target(chip, n);
            }
        })
        .width(Stretch(1.0))
        .col_between(Pixels(6.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        let missing: Vec<Module> = Module::ALL
            .into_iter()
            .filter(|m| !o.contains(&Some(*m)))
            .collect();
        Binding::new(cx, UiData::fx_adding, move |cx, adding| {
            if adding.get(cx) {
                for m in missing.iter().copied() {
                    HStack::new(cx, move |cx| {
                        Element::new(cx)
                            .class("dot")
                            .background_color(theme::css(module_color(m)));
                        Label::new(cx, m.name());
                    })
                    .class("chain-chip")
                    .class("add")
                    .cursor(CursorIcon::Hand)
                    .on_press(move |cx| cx.emit(UiEvent::FxAdd(m)));
                }
            }
        });
        let full = o.iter().all(|m| m.is_some());
        Label::new(cx, "+ Add module")
            .class("add-module")
            .toggle_class("unavailable", full)
            .toggle_class("open", UiData::fx_adding)
            .cursor(CursorIcon::Hand)
            .on_press(move |cx| {
                if !full {
                    cx.emit(UiEvent::FxToggleAdding);
                }
            });

        Label::new(
            cx,
            ParamWidgetBase::make_lens(
                UiData::params,
                |p| &p.fx.quality,
                |p| format!("Oversampling · {}", p.normalized_value_to_string(p.unmodulated_normalized_value(), false)),
            ),
        )
        .class("os-chip")
        .class("quality-chip")
        .toggle_class("on", UiData::params.map(chain_sets_oversampling))
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::FxCycleQuality))
        .tooltip(|cx| {
            Label::new(
                cx,
                "Oversampling for Drive and Clipper together, or each its own (Per module). More: less aliasing, more CPU · click to change",
            );
        });

        HStack::new(cx, |cx| {
            HStack::new(cx, |cx| {
                Element::new(cx).class("power-knob").background_color(
                    UiData::clip_preview
                        .map(|&on| theme::css(if on { theme::GREEN } else { theme::TEXT_SOFT })),
                );
            })
            .class("power")
            .toggle_class("on", UiData::clip_preview);
            Label::new(cx, "Clip preview").class("strong");
        })
        .class("click")
        .width(Auto)
        .col_between(Pixels(8.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0))
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::FxToggleClipPreview))
        .tooltip(|cx| {
            Label::new(cx, "Mark in red where the output passes 0 dBFS");
        });
    })
    .class("panel")
    .class("fx-chain")
    .col_between(Pixels(12.0));
}

/// Cards per row (two rows hold the seven places).
const CARDS_PER_ROW: usize = 4;

fn cards(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    let o = order(&params);
    VStack::new(cx, move |cx| {
        for row in 0..CHAIN_LEN.div_ceil(CARDS_PER_ROW) {
            let params = params.clone();
            HStack::new(cx, move |cx| {
                for col in 0..CARDS_PER_ROW {
                    let place = row * CARDS_PER_ROW + col;
                    match o.get(place) {
                        Some(Some(m)) => card(cx, params.clone(), place, *m),
                        Some(None) => empty_card(cx, place),
                        // Past the last place: keeps the row's columns aligned.
                        None => {
                            Element::new(cx).class("fx-card").class("filler");
                        }
                    }
                }
            })
            .col_between(Pixels(12.0));
        }
    })
    .height(Stretch(1.0))
    .row_between(Pixels(12.0));
}

fn empty_card(cx: &mut Context, place: usize) {
    let card = VStack::new(cx, |cx| {
        Label::new(cx, "Empty place").class("meta");
        Label::new(cx, "+ Add module")
            .class("small-button")
            .cursor(CursorIcon::Hand)
            .on_press(|cx| cx.emit(UiEvent::FxToggleAdding));
    })
    .class("panel")
    .class("fx-card")
    .class("empty")
    .row_between(Pixels(10.0))
    .child_space(Stretch(1.0));
    drop_target(card, place);
}

fn card(cx: &mut Context, params: Arc<KickSurgeonParams>, place: usize, m: Module) {
    let color = module_color(m);
    let on = on_lens(power(m));
    let card = VStack::new(cx, move |cx| {
        HStack::new(cx, move |cx| {
            // Place number in the module's colour (grey when bypassed).
            Label::new(cx, &(place + 1).to_string())
                .class("card-num")
                .background_color(
                    on.map(move |&on| theme::css(if on { color } else { theme::RAISED })),
                )
                .color(on.map(|&on| {
                    theme::css(if on {
                        (0x14, 0x14, 0x16)
                    } else {
                        theme::TEXT_SOFT
                    })
                }));
            // Takes the free space, and gives it up first when the card is narrow.
            Label::new(cx, m.name())
                .class("panel-title")
                .width(Stretch(1.0))
                .min_width(Pixels(0.0))
                .text_wrap(false);
            if m == Module::Drive {
                Label::new(
                    cx,
                    UiData::params.map(|p| format!("{}x", p.fx.drive_factor())),
                )
                .class("os-chip")
                .toggle_class("overridden", UiData::params.map(chain_sets_oversampling))
                .cursor(CursorIcon::Hand)
                .on_press(|cx| {
                    if !chain_sets_oversampling(&UiData::params.get(cx)) {
                        cx.emit(UiEvent::FxCycleDriveOversample);
                    }
                })
                .tooltip(|cx| {
                    Label::new(
                        cx,
                        UiData::params.map(|p| {
                            if chain_sets_oversampling(p) {
                                "Oversampling set for the whole chain (chain bar)"
                            } else {
                                "Oversampling: less aliasing, more CPU · click to change"
                            }
                        }),
                    );
                });
            }
            mini_button(cx, "‹", "Move earlier in the chain", move || {
                UiEvent::FxMove(place, -1)
            });
            mini_button(cx, "›", "Move later in the chain", move || {
                UiEvent::FxMove(place, 1)
            });
            mini_button(cx, "×", "Take out of the chain", move || {
                UiEvent::FxRemove(place)
            });
            HStack::new(cx, move |cx| {
                Element::new(cx).class("power-knob").background_color(
                    on.map(move |&on| theme::css(if on { color } else { theme::TEXT_SOFT })),
                );
            })
            .class("power")
            .toggle_class("on", on)
            .cursor(CursorIcon::Hand)
            .on_press(move |cx| flip(cx, power(m)))
            .tooltip(|cx| {
                Label::new(cx, "On / bypassed");
            });
        })
        .height(Pixels(22.0))
        .col_between(Pixels(6.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0))
        .class("card-head")
        .cursor(CursorIcon::Hand)
        .on_mouse_down(move |cx, button| {
            if button == MouseButton::Left {
                cx.emit(UiEvent::FxDragStart(m));
            }
        });

        VStack::new(cx, move |cx| {
            FxCurve::new(cx, params.clone(), m, color).class("fx-curve");
            HStack::new(cx, move |cx| match m {
                Module::Drive => {
                    knob(cx, "Drive", |p| &p.fx.drive, color);
                    knob(cx, "Tone", |p| &p.fx.drive_tone, color);
                    knob(cx, "Mix", |p| &p.fx.drive_mix, color);
                    knob(cx, "Out", |p| &p.fx.drive_out, color);
                }
                Module::Eq => {
                    knob(cx, "Low", |p| &p.fx.eq_low, color);
                    knob(cx, "Low-mid", |p| &p.fx.eq_mid, color);
                    knob(cx, "Freq", |p| &p.fx.eq_freq, color);
                    knob(cx, "High", |p| &p.fx.eq_high, color);
                }
                Module::Transient => {
                    knob(cx, "Attack", |p| &p.fx.tr_attack, color);
                    knob(cx, "Sustain", |p| &p.fx.tr_sustain, color);
                    knob(cx, "Speed", |p| &p.fx.tr_speed, color);
                    knob(cx, "Mix", |p| &p.fx.tr_mix, color);
                }
                Module::Filter => {
                    knob(cx, "Low cut", |p| &p.fx.filter_low, color);
                    knob(cx, "Slope", |p| &p.fx.filter_slope, color);
                    knob(cx, "High cut", |p| &p.fx.filter_high, color);
                    knob(cx, "Res", |p| &p.fx.filter_res, color);
                }
                Module::Glue => {
                    knob(cx, "Threshold", |p| &p.fx.glue_threshold, color);
                    knob(cx, "Ratio", |p| &p.fx.glue_ratio, color);
                    knob(cx, "Attack", |p| &p.fx.glue_attack, color);
                    knob(cx, "Release", |p| &p.fx.glue_release, color);
                }
                Module::Clipper => {
                    knob(cx, "Ceiling", |p| &p.fx.clip_ceiling, color);
                    knob(cx, "Knee", |p| &p.fx.clip_knee, color);
                    knob(cx, "Oversample", |p| &p.fx.clip_oversample, color)
                        .toggle_class("overridden", UiData::params.map(chain_sets_oversampling))
                        .tooltip(|cx| {
                            Label::new(
                                cx,
                                UiData::params.map(|p| {
                                    if chain_sets_oversampling(p) {
                                        format!(
                                            "Set for the whole chain: {}x (chain bar)",
                                            p.fx.clip_factor()
                                        )
                                    } else {
                                        "Oversampling: less aliasing, more CPU".to_string()
                                    }
                                }),
                            );
                        });
                    knob(cx, "Gain", |p| &p.fx.clip_gain, color);
                }
                Module::Limiter => {
                    knob(cx, "Gain", |p| &p.fx.lim_gain, color);
                    knob(cx, "Ceiling", |p| &p.fx.lim_ceiling, color);
                    knob(cx, "Lookahead", |p| &p.fx.lim_lookahead, color);
                    knob(cx, "Release", |p| &p.fx.lim_release, color);
                }
            })
            .height(Auto)
            .col_between(Pixels(4.0));
        })
        .row_between(Pixels(10.0))
        .toggle_class("off", on.map(|on| !on));
    })
    .class("panel")
    .class("fx-card")
    .toggle_class("dragging", UiData::fx_drag.map(move |d| *d == Some(m)))
    .row_between(Pixels(10.0));
    drop_target(card, place);
}

fn mini_button(
    cx: &mut Context,
    text: &str,
    tip: &str,
    event: impl Fn() -> UiEvent + Send + Sync + 'static,
) {
    let tip = tip.to_string();
    Label::new(cx, text)
        .class("mini-button")
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| cx.emit(event()))
        .tooltip(move |cx| {
            Label::new(cx, &tip);
        });
}

fn output_bar(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    HStack::new(cx, move |cx| {
        VStack::new(cx, |cx| {
            Label::new(
                cx,
                on_lens(|p| &p.fx.on).map(|&on| {
                    if on {
                        "OUTPUT · AFTER FX"
                    } else {
                        "OUTPUT · FX BYPASSED"
                    }
                }),
            )
            .class("meta");
            Label::new(cx, UiData::shared.map(|s| output_summary(&s.render_stats))).class("strong");
            HStack::new(cx, |cx| {
                for (text, after) in [("Before", false), ("After", true)] {
                    Label::new(cx, text)
                        .class("seg")
                        .class("choice")
                        .toggle_class("on", on_lens(|p| &p.fx.on).map(move |&on| on == after))
                        .cursor(CursorIcon::Hand)
                        .on_press(move |cx| {
                            let params = UiData::params.get(cx);
                            if params.fx.on.value() != after {
                                flip(cx, |p| &p.fx.on);
                            }
                        });
                }
            })
            .class("segmented")
            .width(Pixels(150.0));
        })
        .width(Pixels(196.0))
        .row_between(Pixels(6.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        let stats = UiData::shared.get(cx).render_stats.clone();
        FxOutput::new(cx, params.clone(), stats, UiData::clip_preview)
            .width(Stretch(1.0))
            .cursor(CursorIcon::Hand)
            .on_press(|cx| cx.emit(UiEvent::Hit))
            .tooltip(|cx| {
                Label::new(
                    cx,
                    "The kick before (grey) and after (white) the chain · click to play",
                );
            });

        HStack::new(cx, |cx| {
            knob(cx, "Output", |p| &p.output_gain, theme::TEXT_SOFT);
            knob(cx, "Velocity", |p| &p.velocity_sens, theme::CYAN);
        })
        .width(Pixels(140.0));

        VStack::new(cx, |cx| {
            Meter::new(cx, UiData::shared.map(|s| s.peak()))
                .width(Pixels(30.0))
                .height(Pixels(52.0));
            Label::new(cx, "Out").class("meta");
        })
        .width(Pixels(48.0))
        .row_between(Pixels(4.0))
        .child_left(Stretch(1.0))
        .child_right(Stretch(1.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));
    })
    .class("panel")
    .class("fx-output-bar")
    .col_between(Pixels(16.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use Module::*;

    const FULL: Order = [
        Some(Drive),
        Some(Eq),
        Some(Transient),
        Some(Filter),
        Some(Glue),
        Some(Clipper),
        Some(Limiter),
    ];

    #[test]
    fn move_swaps_with_a_neighbour() {
        let o = moved(&FULL, 1, -1);
        assert_eq!(&o[..2], &[Some(Eq), Some(Drive)]);
        assert_eq!(moved(&FULL, 0, -1), FULL);
        assert_eq!(moved(&FULL, 6, 1), FULL);
        assert_eq!(moved(&o, 0, 1), FULL);
    }

    #[test]
    fn remove_closes_the_gap_and_add_appends() {
        let o = removed(&FULL, 2);
        assert_eq!(
            o,
            [
                Some(Drive),
                Some(Eq),
                Some(Filter),
                Some(Glue),
                Some(Clipper),
                Some(Limiter),
                None
            ]
        );
        assert_eq!(added(&o, Transient)[6], Some(Transient));
        assert_eq!(added(&FULL, Drive), FULL);
        // Moving past an empty place is a no-op at the end.
        assert_eq!(moved(&o, 5, 1), o);
    }

    #[test]
    fn drop_takes_the_target_place() {
        // Later: Drive onto Glue's place.
        let o = dropped(&FULL, Drive, 4);
        assert_eq!(
            o,
            [
                Some(Eq),
                Some(Transient),
                Some(Filter),
                Some(Glue),
                Some(Drive),
                Some(Clipper),
                Some(Limiter)
            ]
        );
        // Earlier: Limiter onto the first place.
        assert_eq!(
            dropped(&FULL, Limiter, 0)[..2],
            [Some(Limiter), Some(Drive)]
        );
        // Onto itself: no change.
        assert_eq!(dropped(&FULL, Filter, 3), FULL);
        // Onto an empty place: to the end of the modules.
        let gap = removed(&FULL, 2);
        let o = dropped(&gap, Drive, 6);
        assert_eq!(o[5], Some(Drive));
        assert_eq!(o[6], None);
        // Not in the chain: no change.
        assert_eq!(dropped(&gap, Transient, 0), gap);
    }
}
