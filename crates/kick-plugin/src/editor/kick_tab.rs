//! Kick tab: the layer stack (synth row + up to 12 sample slots on a timeline), the inspector
//! for the selected slot, and the summed kick.

use kick_core::sampler::{add_sample_layer, best_alignment};
use kick_core::{load_sample, render_kick, render_synth_bounce, KickPatch, Sample, SampleRef};
use nih_plug::prelude::{util, BoolParam, EnumParam, FloatParam, Params};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::widgets::{ParamEvent, ParamSlider, RawParamEvent};
use std::sync::Arc;

use super::{enum_segmented, knob, note_name, on_lens, toggle_button, UiData, UiEvent};
use crate::widgets::lane::timeline_seconds;
use crate::widgets::theme::{self, Rgb};
use crate::widgets::{KickView, Lane, Meter, Show};
use crate::KickSurgeonParams;

/// Rows shown before "Show 12 slots" is needed.
const FEW_ROWS: usize = 6;
/// Phase align searches this far either side, in seconds.
const ALIGN_RANGE_S: f32 = 0.005;
/// Sample rate of the phase-align analysis.
const ALIGN_SR: f32 = 24_000.0;

/// What the inspector shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selected {
    Synth,
    Slot(usize),
}

impl Data for Selected {
    fn same(&self, other: &Self) -> bool {
        self == other
    }
}

/// Colour of a slot: the mockup's palette, in order.
pub fn slot_color(slot: usize) -> Rgb {
    const PALETTE: [Rgb; 6] = [
        theme::YELLOW,
        theme::PINK,
        theme::BLUE,
        theme::PURPLE,
        theme::CYAN,
        theme::GREEN,
    ];
    PALETTE[slot % PALETTE.len()]
}

/// Which slots hold a sample (one bit per slot), plus the identity of each sample, so the
/// stack rebuilds when a sample is loaded, replaced or removed (also by a state load).
fn bank_signature(params: &Arc<KickSurgeonParams>) -> u64 {
    let bank = params.samples.read().unwrap_or_else(|e| e.into_inner());
    bank.slots.iter().enumerate().fold(0u64, |h, (i, s)| {
        let id = s.as_ref().map_or(0, |s| Arc::as_ptr(&s.0) as u64);
        h.rotate_left(5) ^ id ^ (i as u64)
    })
}

fn sample_name(params: &KickSurgeonParams, slot: usize) -> Option<(String, String)> {
    let bank = params.samples.read().unwrap_or_else(|e| e.into_inner());
    bank.slots[slot]
        .as_ref()
        .map(|s| (sample_stem(&s.name), s.name.clone()))
}

fn used_slots(params: &KickSurgeonParams) -> Vec<usize> {
    let bank = params.samples.read().unwrap_or_else(|e| e.into_inner());
    (0..bank.slots.len())
        .filter(|&i| bank.slots[i].is_some())
        .collect()
}

// ---------------------------------------------------------------- actions

/// Asks for a file and loads it into `slot` (or the first free slot). Resets the slot's
/// settings and sets its length to the sample's.
pub fn load_into(cx: &mut EventContext, data: &mut UiData, slot: Option<usize>) {
    let params = data.params.clone();
    let target = slot.or_else(|| {
        params
            .samples
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .first_free()
    });
    let Some(target) = target else {
        data.message = "All 12 slots are in use: remove a sample first.".into();
        return;
    };
    data.message = String::new();

    // The dialog must not run a nested event loop inside this handler: baseview's window is
    // borrowed while it handles the click, and a modal loop that re-enters it panics. On
    // macOS the async dialog opens as a sheet and returns at once; elsewhere the dialog runs
    // on its own thread. The file is decoded off the GUI thread and comes back as an event.
    #[cfg(target_os = "macos")]
    {
        let dialog = file_dialog().pick_file();
        cx.spawn(move |proxy| {
            if let Some(file) = block_on(dialog) {
                let _ = proxy.emit(UiEvent::Loaded(target, decode(file.path())));
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    cx.spawn(move |proxy| {
        let dialog = rfd::FileDialog::new()
            .set_title(DIALOG_TITLE)
            .add_filter("Audio", AUDIO_EXTENSIONS);
        if let Some(path) = dialog.pick_file() {
            let _ = proxy.emit(UiEvent::Loaded(target, decode(&path)));
        }
    });
}

const DIALOG_TITLE: &str = "Load a sample into the kick";
const AUDIO_EXTENSIONS: &[&str] = &["wav", "wave", "flac", "mp3"];

#[cfg(target_os = "macos")]
fn file_dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title(DIALOG_TITLE)
        .add_filter("Audio", AUDIO_EXTENSIONS)
}

fn decode(path: &std::path::Path) -> Result<SampleRef, String> {
    load_sample(path).map(SampleRef::from)
}

/// Waits for a future on the current thread (the dialog's completion wakes it).
#[cfg(target_os = "macos")]
pub(super) fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// Puts a decoded sample (from [`load_into`]) into its slot, with fresh slot settings.
pub fn loaded(
    cx: &mut EventContext,
    data: &mut UiData,
    target: usize,
    result: &Result<SampleRef, String>,
) {
    let params = data.params.clone();
    let sample = match result {
        Ok(s) => s.clone(),
        Err(e) => {
            data.message = e.clone();
            return;
        }
    };
    let length_ms = (sample.seconds() * 1000.0).min(3000.0);
    let cut = sample.seconds() >= kick_core::sample::MAX_SAMPLE_SECONDS;
    params
        .samples
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .slots[target] = Some(sample);

    // Fresh settings for the new sample: one undo step per parameter in most hosts.
    for (_, ptr, _) in params.slots[target].param_map() {
        // SAFETY: the pointer comes from `params`, which outlives this call.
        let default = unsafe { ptr.default_normalized_value() };
        cx.emit(RawParamEvent::BeginSetParameter(ptr));
        cx.emit(RawParamEvent::SetParameterNormalized(ptr, default));
        cx.emit(RawParamEvent::EndSetParameter(ptr));
    }
    let len = &params.slots[target].length_ms;
    cx.emit(ParamEvent::BeginSetParameter(len).upcast());
    cx.emit(ParamEvent::SetParameter(len, length_ms).upcast());
    cx.emit(ParamEvent::EndSetParameter(len).upcast());

    data.selected = Selected::Slot(target);
    data.message = if cut {
        "Long file: kept the first 3 seconds.".into()
    } else {
        String::new()
    };
}

/// Renders the synth into the next free slot (fresh settings, its full length, no extra
/// fade, key follow as the synth's). The synth keeps playing, so the next layer can be
/// designed against the bounced one (until it changes, the two play the same sound).
pub fn bounce_synth(cx: &mut EventContext, data: &mut UiData) {
    let params = data.params.clone();
    let Some(target) = params
        .samples
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .first_free()
    else {
        data.message = "All 12 slots are in use: remove a sample to bounce the synth.".into();
        data.export_status = data.message.clone();
        return;
    };
    let sr = Some(data.shared.sample_rate())
        .filter(|&r| r > 0.0)
        .unwrap_or(crate::export::FALLBACK_RATE);
    let Some(kick) = render_synth_bounce(&params.patch(), sr) else {
        data.message = "The synth is silent (muted or all layers off): nothing to bounce.".into();
        data.export_status = data.message.clone();
        return;
    };
    let bounces = {
        let bank = params.samples.read().unwrap_or_else(|e| e.into_inner());
        bank.slots
            .iter()
            .flatten()
            .filter(|s| s.name.starts_with("Synth bounce"))
            .count()
    };
    let name = format!("Synth bounce {}", bounces + 1);
    let sample: SampleRef = Sample::new(name.clone(), sr, kick.left, kick.right).into();
    let length_ms = (sample.seconds() * 1000.0).min(3000.0);
    params
        .samples
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .slots[target] = Some(sample);

    let slot = &params.slots[target];
    for (_, ptr, _) in slot.param_map() {
        // SAFETY: the pointer comes from `params`, which outlives this call.
        let default = unsafe { ptr.default_normalized_value() };
        cx.emit(RawParamEvent::BeginSetParameter(ptr));
        cx.emit(RawParamEvent::SetParameterNormalized(ptr, default));
        cx.emit(RawParamEvent::EndSetParameter(ptr));
    }
    set_float(cx, &slot.length_ms, length_ms);
    set_float(cx, &slot.fade_out_ms, 0.0);
    set_bool(cx, &slot.key_follow, params.key_follow.value());

    data.selected = Selected::Slot(target);
    data.message = format!(
        "{name} in slot {:02}. The synth still plays: change it for the next layer (M on the \
         Synth row to hear the bounce alone).",
        target + 1
    );
    // Also in the tab bar, seen from the Synth tab too.
    data.export_status = format!(
        "Synth bounced to slot {:02} · now change the synth for the next layer",
        target + 1
    );
}

fn set_float(cx: &mut EventContext, p: &FloatParam, v: f32) {
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, v).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

fn set_bool(cx: &mut EventContext, p: &BoolParam, v: bool) {
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, v).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

/// New audio for a slot (the dice), keeping its settings; the length follows the sample.
pub fn replaced(
    cx: &mut EventContext,
    data: &mut UiData,
    slot: usize,
    result: &Result<SampleRef, String>,
) {
    let sample = match result {
        Ok(s) => s.clone(),
        Err(e) => {
            data.message = e.clone();
            return;
        }
    };
    let params = data.params.clone();
    let length_ms = (sample.seconds() * 1000.0).min(3000.0);
    let name = sample_stem(&sample.name);
    params
        .samples
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .slots[slot] = Some(sample);
    let len = &params.slots[slot].length_ms;
    cx.emit(ParamEvent::BeginSetParameter(len).upcast());
    cx.emit(ParamEvent::SetParameter(len, length_ms).upcast());
    cx.emit(ParamEvent::EndSetParameter(len).upcast());
    data.message = format!("Slot {:02}: {name}", slot + 1);
}

fn sample_stem(name: &str) -> String {
    std::path::Path::new(name)
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string())
}

pub fn remove(cx: &mut EventContext, data: &mut UiData, slot: usize) {
    let params = data.params.clone();
    params
        .samples
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .slots[slot] = None;
    // Clear mute/solo so an empty slot cannot silence the others.
    for p in [&params.slots[slot].solo, &params.slots[slot].mute] {
        cx.emit(ParamEvent::BeginSetParameter(p).upcast());
        cx.emit(ParamEvent::SetParameter(p, false).upcast());
        cx.emit(ParamEvent::EndSetParameter(p).upcast());
    }
    if data.selected == Selected::Slot(slot) {
        data.selected = Selected::Synth;
    }
    data.message.clear();
}

/// Moves each sample layer by up to ±5 ms so its waveform lines up with what is under it:
/// the synth layers, or the first sample layer if the synth is silent.
pub fn phase_align(cx: &mut EventContext, data: &mut UiData) {
    let params = data.params.clone();
    let patch = params.patch();
    let audible: Vec<usize> = (0..patch.slots.len())
        .filter(|&i| patch.slot_audible(i))
        .collect();

    let mut synth_only = patch.clone();
    for s in synth_only.slots.iter_mut() {
        s.sample = None;
    }
    let synth = render_kick(&synth_only, ALIGN_SR).mid();
    let synth_heard = synth.iter().any(|v| v.abs() > 1e-4);
    let len = (3.0 * ALIGN_SR) as usize;

    let render_slot = |patch: &KickPatch, i: usize| {
        let (mut l, mut r) = (vec![0.0; len], vec![0.0; len]);
        add_sample_layer(&patch.slots[i], ALIGN_SR, 1.0, &mut l, &mut r);
        l.iter()
            .zip(&r)
            .map(|(a, b)| (a + b) * 0.5)
            .collect::<Vec<f32>>()
    };
    let (reference, to_align): (Vec<f32>, &[usize]) = if synth_heard {
        let mut r = synth;
        r.resize(len, 0.0);
        (r, &audible[..])
    } else if let Some((&first, rest)) = audible.split_first() {
        (render_slot(&patch, first), rest)
    } else {
        data.message = "Nothing to align: load samples first.".into();
        return;
    };

    let mut moved = 0;
    for &i in to_align {
        let layer = render_slot(&patch, i);
        let start = (patch.slots[i].settings.start_s * ALIGN_SR) as usize;
        if start >= len {
            continue;
        }
        let shift = best_alignment(
            &reference[start..],
            &layer[start..],
            ALIGN_SR,
            ALIGN_RANGE_S,
        );
        if shift.abs() * ALIGN_SR < 0.5 {
            continue;
        }
        let p = &params.slots[i].start_ms;
        let new_start = (p.value() + shift * 1000.0).max(0.0);
        cx.emit(ParamEvent::BeginSetParameter(p).upcast());
        cx.emit(ParamEvent::SetParameter(p, new_start).upcast());
        cx.emit(ParamEvent::EndSetParameter(p).upcast());
        moved += 1;
    }
    data.message = match moved {
        0 => "Already aligned.".into(),
        1 => "Aligned 1 layer.".into(),
        n => format!("Aligned {n} layers."),
    };
}

// ---------------------------------------------------------------- page

pub fn kick_page(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    VStack::new(cx, move |cx| {
        let p = params.clone();
        HStack::new(cx, move |cx| {
            stack_panel(cx, p.clone());
            let p = p.clone();
            Binding::new(cx, UiData::show_library, move |cx, show| {
                if show.get(cx) {
                    super::library_ui::library_panel(cx);
                } else {
                    inspector(cx, p.clone());
                }
            });
        })
        .height(Pixels(516.0))
        .col_between(Pixels(16.0));
        sum_panel(cx, params.clone());
    })
    .row_between(Pixels(16.0));
}

fn stack_panel(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    VStack::new(cx, move |cx| {
        // Header.
        HStack::new(cx, |cx| {
            Label::new(cx, "SAMPLE LAYERS").class("meta");
            Label::new(
                cx,
                UiData::params.map(|p| format!("{} of 12 slots", used_slots(p).len())),
            )
            .class("strong");
            Label::new(cx, UiData::message)
                .class("meta")
                .class("message")
                .width(Stretch(1.0));
            Label::new(cx, "Library")
                .class("chip")
                .class("button")
                .toggle_class("on", UiData::show_library)
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::ToggleLibrary))
                .tooltip(|cx| {
                    Label::new(
                        cx,
                        "Factory and your own samples: preview, then drag onto a slot",
                    );
                });
            Label::new(
                cx,
                UiData::show_all.map(|all| {
                    if *all {
                        format!("Show {FEW_ROWS} slots")
                    } else {
                        "Show 12 slots".to_string()
                    }
                }),
            )
            .class("chip")
            .class("button")
            .cursor(CursorIcon::Hand)
            .on_press(|cx| cx.emit(UiEvent::ToggleShowAll));
            Label::new(cx, "+ Add sample")
                .class("chip")
                .class("on")
                .class("button")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::Load(None)))
                .tooltip(|cx| {
                    Label::new(cx, "Load a WAV, FLAC or MP3 into the next free slot");
                });
        })
        .height(Pixels(30.0))
        .col_between(Pixels(8.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        time_axis(cx, 216.0);

        let params = params.clone();
        Binding::new(cx, UiData::show_all, move |cx, all| {
            let all = all.get(cx);
            let params = params.clone();
            Binding::new(cx, UiData::params.map(bank_signature), move |cx, _| {
                let params = params.clone();
                ScrollView::new(cx, 0.0, 0.0, false, true, move |cx| {
                    rows(cx, params.clone(), all);
                })
                .height(Stretch(1.0));
            });
        });
    })
    .class("panel")
    .width(Stretch(1.0))
    .child_space(Pixels(16.0))
    .row_between(Pixels(8.0));
}

/// "0 ms · 100 · … " over the timeline, starting `indent` px from the left.
fn time_axis(cx: &mut Context, indent: f32) {
    HStack::new(cx, |cx| {
        for i in 0..=6 {
            if i > 0 {
                Element::new(cx).width(Stretch(1.0));
            }
            Label::new(
                cx,
                UiData::params.map(move |p| {
                    let ms = timeline_seconds(p) * 1000.0 * i as f32 / 6.0;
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
    .height(Pixels(14.0))
    .child_left(Pixels(indent))
    .child_right(Pixels(10.0));
}

fn rows(cx: &mut Context, params: Arc<KickSurgeonParams>, all: bool) {
    VStack::new(cx, move |cx| {
        synth_row(cx, params.clone(), all);
        let used = used_slots(&params);
        if all {
            for slot in 0..12 {
                if used.contains(&slot) {
                    sample_row(cx, params.clone(), slot, true);
                } else {
                    empty_row(cx, slot);
                }
            }
        } else if used.is_empty() {
            Label::new(
                cx,
                "No samples yet. + Add sample loads a WAV, FLAC or MP3 into the stack; the \
                 synth layers above come from the Synth tab.",
            )
            .class("soon-text")
            .child_top(Pixels(12.0));
        } else {
            for slot in used {
                sample_row(cx, params.clone(), slot, false);
            }
        }
    })
    .height(Auto)
    .row_between(Pixels(if all { 3.0 } else { 6.0 }))
    .child_right(Pixels(4.0));
}

/// Clicking the Synth row (anywhere but its buttons) opens the Synth tab.
fn open_synth(cx: &mut EventContext) {
    cx.emit(UiEvent::Select(Selected::Synth));
    cx.emit(UiEvent::SetTab(super::Tab::Synth));
}

/// The synth layers, as one row of the stack.
fn synth_row(cx: &mut Context, params: Arc<KickSurgeonParams>, compact: bool) {
    let color = theme::TEXT_SOFT;
    HStack::new(cx, move |cx| {
        VStack::new(cx, |cx| {
            HStack::new(cx, |cx| {
                Element::new(cx)
                    .class("slot-dot")
                    .background_color(theme::css(color));
                Label::new(cx, "Synth")
                    .class("row-name")
                    .on_press(open_synth)
                    .tooltip(|cx| {
                        Label::new(cx, "Click · Body · Rumble: click the row to edit them");
                    });
                Element::new(cx).width(Stretch(1.0));
                if !compact {
                    bounce_chip(cx);
                } else {
                    // No room for Bounce beside the buttons: it stays in the layer mix and
                    // the inspector.
                    row_buttons(
                        cx,
                        |p| &p.synth_mute,
                        |p| &p.synth_solo,
                        |p| &p.synth_lock,
                        |p| &p.key_follow,
                    );
                }
            })
            .height(Pixels(20.0))
            .col_between(Pixels(6.0))
            .child_top(Stretch(1.0))
            .child_bottom(Stretch(1.0))
            .on_press(open_synth);
            if !compact {
                row_buttons(
                    cx,
                    |p| &p.synth_mute,
                    |p| &p.synth_solo,
                    |p| &p.synth_lock,
                    |p| &p.key_follow,
                );
            }
        })
        .class("row-head")
        .on_press(open_synth);
        KickView::new(cx, params.clone(), Show::Synth, theme::BLUE)
            .class("lane")
            .on_press(open_synth)
            .toggle_class(
                "muted",
                UiData::params.map(|p| p.patch().synth_gains() == (0.0, 0.0, 0.0)),
            );
    })
    .class("row")
    .toggle_class("compact", compact)
    .toggle_class("selected", UiData::selected.map(|s| *s == Selected::Synth))
    .cursor(CursorIcon::Hand)
    .on_press(open_synth);
}

fn sample_row(cx: &mut Context, params: Arc<KickSurgeonParams>, slot: usize, compact: bool) {
    let color = slot_color(slot);
    let (name, file) = sample_name(&params, slot).unwrap_or_default();
    HStack::new(cx, move |cx| {
        VStack::new(cx, move |cx| {
            HStack::new(cx, |cx| {
                if compact {
                    Label::new(cx, &format!("{:02}", slot + 1))
                        .class("meta")
                        .width(Pixels(16.0));
                }
                Element::new(cx)
                    .class("slot-dot")
                    .background_color(theme::css(color));
                let file_tip = file.clone();
                Label::new(cx, &name)
                    .class("row-name")
                    .width(Stretch(1.0))
                    .text_wrap(false)
                    .on_press(move |cx| cx.emit(UiEvent::Select(Selected::Slot(slot))))
                    .tooltip(move |cx| {
                        Label::new(cx, &file_tip);
                    });
                dice_button(cx, slot);
                if compact {
                    row_buttons(
                        cx,
                        move |p| &p.slots[slot].mute,
                        move |p| &p.slots[slot].solo,
                        move |p| &p.slots[slot].lock,
                        move |p| &p.slots[slot].key_follow,
                    );
                } else {
                    Label::new(cx, &format!("{:02}", slot + 1)).class("meta");
                }
            })
            .height(Pixels(20.0))
            .col_between(Pixels(6.0))
            .child_top(Stretch(1.0))
            .child_bottom(Stretch(1.0))
            .on_press(move |cx| cx.emit(UiEvent::Select(Selected::Slot(slot))));
            if !compact {
                row_buttons(
                    cx,
                    move |p| &p.slots[slot].mute,
                    move |p| &p.slots[slot].solo,
                    move |p| &p.slots[slot].lock,
                    move |p| &p.slots[slot].key_follow,
                );
            }
        })
        .class("row-head")
        .on_press(move |cx| cx.emit(UiEvent::Select(Selected::Slot(slot))));
        Lane::new(cx, params.clone(), slot, color, move |cx| {
            cx.emit(UiEvent::Select(Selected::Slot(slot)))
        })
        .class("lane")
        .cursor(CursorIcon::Hand);
    })
    .class("row")
    .toggle_class("compact", compact)
    .toggle_class(
        "selected",
        UiData::selected.map(move |s| *s == Selected::Slot(slot)),
    )
    .on_press(move |cx| cx.emit(UiEvent::Select(Selected::Slot(slot))))
    .library_drop(slot);
}

/// Random sample from the same library category, keeping the slot's settings.
fn dice_button(cx: &mut Context, slot: usize) {
    Label::new(cx, "RND")
        .class("ms")
        .class("dice")
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| cx.emit(UiEvent::Dice(slot)))
        .tooltip(|cx| {
            Label::new(cx, "Random sample from the same library category");
        });
}

/// Rows take a library item dropped on them.
trait LibraryDrop {
    fn library_drop(self, slot: usize) -> Self;
}

impl<V: View> LibraryDrop for Handle<'_, V> {
    fn library_drop(self, slot: usize) -> Self {
        self.toggle_class("drop-target", UiData::lib_drag.map(|d| d.is_some()))
            .on_mouse_up(move |cx, button| {
                if button == MouseButton::Left {
                    cx.emit(UiEvent::LibDrop(slot));
                }
            })
    }
}

fn empty_row(cx: &mut Context, slot: usize) {
    HStack::new(cx, move |cx| {
        HStack::new(cx, |cx| {
            Label::new(cx, &format!("{:02}", slot + 1))
                .class("meta")
                .width(Pixels(16.0));
            Element::new(cx)
                .class("slot-dot")
                .background_color(theme::css(theme::RULE));
            Label::new(cx, "Empty").class("row-name").class("soft");
        })
        .class("row-head")
        .col_between(Pixels(6.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));
        Label::new(cx, "Click to load a sample into this slot")
            .class("empty-slot")
            .cursor(CursorIcon::Hand)
            .on_press(move |cx| cx.emit(UiEvent::Load(Some(slot))));
    })
    .class("row")
    .class("compact")
    .library_drop(slot);
}

/// M, S, L (lock) and KEY buttons of a row.
fn row_buttons<M, S, L, K>(cx: &mut Context, mute: M, solo: S, lock: L, key: K)
where
    M: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
    S: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
    L: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
    K: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    HStack::new(cx, move |cx| {
        toggle_button(cx, "M", "Mute", mute);
        toggle_button(cx, "S", "Solo", solo);
        toggle_button(cx, "L", "Keep this layer when randomising", lock);
        toggle_button(cx, "KEY", "Follow the played note", key);
    })
    .class("row-buttons")
    .width(Auto)
    .height(Auto)
    .col_between(Pixels(4.0));
}

// ---------------------------------------------------------------- inspector

fn inspector(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    VStack::new(cx, move |cx| {
        let params = params.clone();
        Binding::new(cx, UiData::selected, move |cx, selected| {
            let params = params.clone();
            Binding::new(
                cx,
                UiData::params.map(bank_signature),
                move |cx, _| match selected.get(cx) {
                    Selected::Slot(slot) if sample_name(&params, slot).is_some() => {
                        slot_inspector(cx, params.clone(), slot)
                    }
                    _ => synth_inspector(cx),
                },
            );
        });
    })
    .class("panel")
    .width(Pixels(340.0))
    .child_space(Pixels(16.0));
}

fn inspector_title(cx: &mut Context, color: Rgb, name: &str, note: &str) {
    HStack::new(cx, |cx| {
        Element::new(cx)
            .class("dot")
            .background_color(theme::css(color));
        Label::new(cx, name).class("inspector-title");
        Element::new(cx).width(Stretch(1.0));
        Label::new(cx, note).class("meta");
    })
    .height(Pixels(24.0))
    .col_between(Pixels(8.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

/// Small "Bounce" button for the Synth row and the Synth tab.
pub(super) fn bounce_chip(cx: &mut Context) {
    Label::new(cx, "Bounce ↓")
        .class("chip")
        .class("button")
        .class("primary-chip")
        .class("mini-chip")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::BounceSynth))
        .tooltip(|cx| {
            Label::new(
                cx,
                "Bounce synth to slot: render the synth into the next free slot. The synth \
                 keeps playing: change it to make the next layer",
            );
        });
}

fn synth_inspector(cx: &mut Context) {
    VStack::new(cx, |cx| {
        inspector_title(cx, theme::TEXT_SOFT, "Synth", "SYNTH LAYERS");
        Label::new(
            cx,
            "Click, Body and Rumble from the Synth tab, summed and shaped by To Kick. They \
             start at 0 ms; place the sample layers around them.",
        )
        .class("soon-text");
        HStack::new(cx, |cx| {
            Label::new(cx, "Open the Synth tab")
                .class("chip")
                .class("button")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::SetTab(super::Tab::Synth)));
            Label::new(cx, "Bounce to slot")
                .class("chip")
                .class("button")
                .class("primary-chip")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::BounceSynth))
                .tooltip(|cx| {
                    Label::new(
                        cx,
                        "Render the synth into the next free slot. The synth keeps playing: \
                         change it to make the next layer",
                    );
                });
        })
        .height(Auto)
        .col_between(Pixels(8.0));
        Label::new(
            cx,
            "Bounce to slot freezes the synth as a sample layer (solo a synth layer first to \
             bounce only that one). Make a new synth sound, bounce again: several synth \
             layers, each with its own placement, fades, pitch and filters.",
        )
        .class("soon-text");
        Label::new(
            cx,
            "Select a sample row to edit its volume, pitch, placement, filters and fades.",
        )
        .class("soon-text");
    })
    .row_between(Pixels(12.0));
}

fn slot_inspector(cx: &mut Context, params: Arc<KickSurgeonParams>, slot: usize) {
    let color = slot_color(slot);
    let (name, file) = sample_name(&params, slot).unwrap_or_default();
    VStack::new(cx, move |cx| {
        inspector_title(
            cx,
            color,
            &name,
            &format!("SLOT {:02} · SELECTED", slot + 1),
        );

        // Sample box.
        VStack::new(cx, move |cx| {
            KickView::new(cx, params.clone(), Show::Sample(slot), color).height(Pixels(36.0));
            HStack::new(cx, move |cx| {
                VStack::new(cx, move |cx| {
                    Label::new(cx, &file).class("strong").class("file");
                    Label::new(
                        cx,
                        UiData::params.map(move |p| {
                            let bank = p.samples.read().unwrap_or_else(|e| e.into_inner());
                            match &bank.slots[slot] {
                                Some(s) => match s.root_hz() {
                                    Some(hz) => {
                                        let (note, _) = note_name(hz);
                                        format!("{:.2} s · root {hz:.0} Hz ({note})", s.seconds())
                                    }
                                    None => format!("{:.2} s · no clear root", s.seconds()),
                                },
                                None => String::new(),
                            }
                        }),
                    )
                    .class("meta");
                })
                .width(Stretch(1.0))
                .height(Auto);
                Label::new(cx, "Replace")
                    .class("small-button")
                    .cursor(CursorIcon::Hand)
                    .on_press(move |cx| cx.emit(UiEvent::Load(Some(slot))));
                Label::new(cx, "Remove")
                    .class("small-button")
                    .cursor(CursorIcon::Hand)
                    .on_press(move |cx| cx.emit(UiEvent::Remove(slot)));
            })
            .height(Auto)
            .col_between(Pixels(6.0))
            .child_top(Stretch(1.0))
            .child_bottom(Stretch(1.0));
        })
        .class("inspector-box")
        .height(Auto)
        .row_between(Pixels(8.0));

        // Knobs, 4 x 2.
        HStack::new(cx, move |cx| {
            knob(cx, "Volume", move |p| &p.slots[slot].volume, color);
            knob(cx, "Pitch", move |p| &p.slots[slot].pitch_st, color);
            knob(cx, "Start", move |p| &p.slots[slot].start_ms, color);
            knob(cx, "Length", move |p| &p.slots[slot].length_ms, color);
        })
        .height(Auto);
        HStack::new(cx, move |cx| {
            knob(cx, "Low-pass", move |p| &p.slots[slot].lowpass, color);
            knob(cx, "High-pass", move |p| &p.slots[slot].highpass, color);
            knob(cx, "Drive", move |p| &p.slots[slot].drive, color);
            knob(cx, "Width", move |p| &p.slots[slot].width, color);
        })
        .height(Auto);

        fade_row(
            cx,
            "Fade in",
            move |p| &p.slots[slot].fade_in_ms,
            move |p| &p.slots[slot].fade_in_curve,
        );
        fade_row(
            cx,
            "Fade out",
            move |p| &p.slots[slot].fade_out_ms,
            move |p| &p.slots[slot].fade_out_curve,
        );

        HStack::new(cx, move |cx| {
            switch(cx, "Key follow", color, move |p| &p.slots[slot].key_follow);
            Element::new(cx).width(Stretch(1.0));
            switch(cx, "Lock on randomise", color, move |p| &p.slots[slot].lock);
        })
        .height(Pixels(20.0));
    })
    .row_between(Pixels(12.0));
}

fn fade_row<T, C>(cx: &mut Context, name: &str, time: T, curve: C)
where
    T: Fn(&Arc<KickSurgeonParams>) -> &FloatParam + Copy + Send + Sync + 'static,
    C: Fn(&Arc<KickSurgeonParams>) -> &EnumParam<crate::params::Curve>
        + Copy
        + Send
        + Sync
        + 'static,
{
    VStack::new(cx, move |cx| {
        HStack::new(cx, move |cx| {
            Label::new(cx, name).class("strong").width(Pixels(64.0));
            ParamSlider::new(cx, UiData::params, time)
                .class("fade-slider")
                .width(Stretch(1.0));
        })
        .height(Pixels(22.0))
        .col_between(Pixels(8.0));
        enum_segmented(cx, curve, &[]);
    })
    .height(Auto)
    .row_between(Pixels(6.0));
}

/// A labelled on/off switch bound to a boolean parameter.
fn switch<F>(cx: &mut Context, name: &str, color: Rgb, param: F)
where
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    HStack::new(cx, move |cx| {
        HStack::new(cx, move |cx| {
            Element::new(cx)
                .class("power-knob")
                .background_color(on_lens(param).map(move |&on| {
                    if on {
                        theme::css(color)
                    } else {
                        theme::css(theme::TEXT_SOFT)
                    }
                }));
        })
        .class("power")
        .toggle_class("on", on_lens(param))
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| super::flip(cx, param));
        Label::new(cx, name).class("strong");
    })
    .width(Auto)
    .col_between(Pixels(8.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

// ---------------------------------------------------------------- summed kick

fn sum_panel(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    HStack::new(cx, move |cx| {
        VStack::new(cx, |cx| {
            Label::new(cx, "SUMMED KICK").class("meta");
            Label::new(
                cx,
                UiData::shared.map(|s| {
                    let stats = &s.render_stats;
                    let ms = stats.kick_ms.load(std::sync::atomic::Ordering::Relaxed);
                    let db = util::gain_to_db(stats.kick_peak());
                    if db < -90.0 {
                        format!("{ms} ms · silent")
                    } else {
                        format!("{ms} ms · peak {db:.1} dB")
                    }
                }),
            )
            .class("strong");
            HStack::new(cx, |cx| {
                Label::new(cx, "Phase align")
                    .class("small-button")
                    .cursor(CursorIcon::Hand)
                    .on_press(|cx| cx.emit(UiEvent::PhaseAlign))
                    .tooltip(|cx| {
                        Label::new(
                            cx,
                            "Nudge each sample layer (±5 ms) so it lines up with the synth",
                        );
                    });
                Label::new(cx, "Auto gain")
                    .class("small-button")
                    .toggle_class("on", on_lens(|p| &p.auto_gain))
                    .cursor(CursorIcon::Hand)
                    .on_press(|cx| super::flip(cx, |p| &p.auto_gain))
                    .tooltip(|cx| {
                        Label::new(cx, "Bring the kick's peak to −1 dBFS");
                    });
            })
            .height(Auto)
            .col_between(Pixels(6.0));
        })
        .width(Pixels(196.0))
        .row_between(Pixels(6.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        KickView::new(cx, params.clone(), Show::Sum, theme::TEXT)
            .width(Stretch(1.0))
            .on_press(|cx| cx.emit(UiEvent::Hit))
            .cursor(CursorIcon::Hand)
            .tooltip(|cx| {
                Label::new(cx, "Click to play the kick");
            });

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
    .height(Stretch(1.0))
    .col_between(Pixels(16.0))
    .child_left(Pixels(16.0))
    .child_right(Pixels(16.0))
    .child_top(Pixels(12.0))
    .child_bottom(Pixels(12.0));
}
