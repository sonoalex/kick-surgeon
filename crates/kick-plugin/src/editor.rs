//! Kick Surgeon editor (vizia), following the dark UI mockup: header, three tabs
//! (Kick · Synth · FX), kick display, layer mix and one panel per synth layer.
//!
//! The Kick, Synth and FX tabs, presets, the sample library and export (drag-out, Export…,
//! Reveal) are live.

use nih_plug::prelude::{util, BoolParam, Editor, Enum, EnumParam, FloatParam, GuiContext, Param};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::widgets::param_base::ParamWidgetBase;
use nih_plug_vizia::widgets::{ParamEvent, RawParamEvent, ResizeHandle};
use nih_plug_vizia::{assets, create_vizia_editor, ViziaState, ViziaTheming};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::history::Snapshot;
use crate::library::{self, Item};
use crate::params::LayerSwitches;
use crate::presets::{self, Preset};
use crate::tuning::{self, note_name};
use crate::widgets::theme::{self, Rgb};
use crate::widgets::waveform::{self, DisplayMode};
use crate::widgets::{BpmField, Fader, Knob, Logo, Meter, Waveform};
use crate::{KickSurgeonParams, Shared, LOOP_BPM};
use library_ui::LibSource;
use std::path::PathBuf;

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 840;

const POPPINS_REGULAR: &[u8] = include_bytes!("../assets/fonts/Poppins-Regular.ttf");
const POPPINS_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Poppins-Medium.ttf");

pub(crate) fn default_state() -> Arc<ViziaState> {
    ViziaState::new(|| (WIDTH, HEIGHT))
}

/// The editor's tabs, in signal-flow order: Synth → Layers (the stack, shown as "Kick" in
/// code) → FX → out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Data)]
enum Tab {
    Synth,
    Kick,
    Fx,
}

impl Tab {
    fn tagline(self) -> &'static str {
        match self {
            Tab::Synth => "CLICK · BODY · RUMBLE",
            Tab::Kick => "SYNTH + UP TO 12 SAMPLES ON A TIMELINE",
            Tab::Fx => "EFFECTS ON THE WHOLE KICK, TOP TO BOTTOM",
        }
    }

    /// Step number and name on the tab.
    fn title(self) -> &'static str {
        match self {
            Tab::Synth => "1  Synth",
            Tab::Kick => "2  Layers",
            Tab::Fx => "3  FX",
        }
    }

    /// One line on the tab with what the step holds now.
    fn summary(self, p: &KickSurgeonParams) -> String {
        match self {
            Tab::Synth => {
                let patch = p.patch();
                let (click, body, rumble) = patch.synth_gains();
                let heard: Vec<&str> = [(click, "Click"), (body, "Body"), (rumble, "Rumble")]
                    .into_iter()
                    .filter(|(g, _)| *g > 0.0)
                    .map(|(_, n)| n)
                    .collect();
                if heard.is_empty() {
                    "silent".into()
                } else {
                    let (note, _) = note_name(patch.body.end_hz);
                    format!("{note} · {}", heard.join(" + "))
                }
            }
            Tab::Kick => {
                let patch = p.patch();
                let samples = patch.used_slots();
                let synth = patch.synth_gains() != (0.0, 0.0, 0.0);
                match (synth, samples) {
                    (true, 0) => "synth only".into(),
                    (true, 1) => "synth + 1 sample".into(),
                    (true, n) => format!("synth + {n} samples"),
                    (false, 0) => "empty".into(),
                    (false, 1) => "1 sample".into(),
                    (false, n) => format!("{n} samples"),
                }
            }
            Tab::Fx => {
                let fx = p.fx.settings();
                let on = fx
                    .order
                    .iter()
                    .flatten()
                    .filter(|&&m| fx.module_on(m))
                    .count();
                let placed = fx.order.iter().flatten().count();
                if !fx.on {
                    "bypassed".into()
                } else if on == 0 {
                    "nothing on".into()
                } else {
                    format!("{on} of {placed} on")
                }
            }
        }
    }
}

mod clone_ui;
mod export_ui;
mod fx_tab;
mod kick_tab;
mod library_ui;
mod preset_ui;
use kick_tab::Selected;

#[derive(Lens)]
struct UiData {
    params: Arc<KickSurgeonParams>,
    shared: Arc<Shared>,
    looping: bool,
    /// The preview loop's tempo.
    loop_bpm: f32,
    tab: Tab,
    /// Kick tab: the row shown in the inspector.
    selected: Selected,
    /// Kick tab: all 12 slots in compact rows.
    show_all: bool,
    /// Synth tab: what the display shows.
    display: DisplayMode,
    /// Kick tab: the last load error or action result.
    message: String,
    /// FX tab: the "+ Add module" choices are showing.
    fx_adding: bool,
    /// FX tab: mark where the output passes 0 dBFS.
    clip_preview: bool,
    /// Synth tab: a clone is being picked or fitted.
    cloning: bool,
    /// Synth tab: the clone also puts the reference's attack in a sample slot.
    clone_attack: bool,
    /// FX tab: the module being dragged to a new place.
    fx_drag: Option<kick_core::Module>,

    /// Host connection: reads and restores the whole state (presets, A/B).
    gui: Arc<dyn GuiContext>,
    /// Factory presets, then the user's.
    presets: Arc<Vec<Preset>>,
    /// Bumped when `presets` is re-read, so the browser rebuilds.
    presets_version: u32,
    /// The loaded preset, if the sound still is one.
    preset: Option<usize>,
    preset_name: String,
    /// Shown under the name: the category, or a note.
    preset_category: String,
    /// 0 = A, 1 = B.
    ab_side: usize,
    ab: [Option<preset_ui::AbSide>; 2],
    /// The preset browser is open in place of the tab.
    browsing: bool,
    /// The browser's category (`None` = all). Also limits ‹ ›.
    browse_category: Option<String>,
    /// The header shows the name field of Save.
    saving: bool,
    save_name: String,
    /// The user preset whose delete button was clicked once.
    confirm_delete: Option<usize>,

    /// Kick tab: the library panel shows in place of the inspector.
    show_library: bool,
    library: Arc<Vec<Item>>,
    lib_settings: library::Settings,
    /// Bumped when `library` or the favourites change.
    lib_version: u32,
    /// Bumped when anything the list shows changes (items, source, category, search).
    lib_view: u32,
    lib_source: LibSource,
    lib_category: Option<String>,
    lib_search: String,
    /// The library item being dragged onto a slot.
    lib_drag: Option<usize>,
    /// The library item being previewed.
    previewing: Option<usize>,

    /// The mouse went down on the drag-out pill here (window pixels); a drag starts once it
    /// moves far enough.
    drag_armed: Option<(f32, f32)>,
    /// The last file written by drag-out or Export…
    last_export: Option<PathBuf>,
    /// The last export's result, shown in the tab bar.
    export_status: String,

    /// Randomise also rolls the unlocked slots' samples.
    roll_samples: bool,
    /// Randomise style (index into `presets::STYLES`, 0 = Any).
    rnd_style: usize,
    /// CHAOS rolls, on top of Randomise and with their own dice: bit 0 pitch, bit 1 FX.
    chaos: u8,
    /// Undo / redo availability (the history itself is in `Shared`).
    can_undo: bool,
    can_redo: bool,
}

enum UiEvent {
    Hit,
    ToggleLoop,
    SetLoopBpm(f32),
    SetTab(Tab),
    Select(Selected),
    ToggleShowAll,
    SetDisplay(DisplayMode),
    /// Load a file into this slot, or the first free one.
    Load(Option<usize>),
    /// A file picked by `Load` was decoded (off the GUI thread) for this slot.
    Loaded(usize, Result<kick_core::SampleRef, String>),
    Remove(usize),
    PhaseAlign,
    BounceSynth,
    /// Move the module at this chain place one place earlier (-1) or later (+1).
    FxMove(usize, i32),
    FxRemove(usize),
    FxAdd(kick_core::Module),
    FxToggleAdding,
    FxToggleClipPreview,
    FxCycleDriveOversample,
    FxCycleQuality,
    /// The mouse went down on a module's chip or card title: it may be dragged.
    FxDragStart(kick_core::Module),
    /// The mouse came up over this place while dragging.
    FxDrop(usize),
    /// The mouse came up anywhere: the drag is over.
    FxDragEnd,
    PresetStep(i32),
    PresetLoad(usize),
    PresetRescan,
    PresetDelete(usize),
    ToggleBrowser,
    BrowseCategory(Option<String>),
    AbSelect(usize),
    Randomise,
    SaveStart,
    SaveEdit(String),
    SaveConfirm,
    SaveCancel,
    ToggleLibrary,
    LibSource(LibSource),
    LibCategory(Option<String>),
    LibSearch(String),
    LibPreview(usize),
    LibPreviewReady(usize, Result<kick_core::SampleRef, String>),
    LibFavourite(usize),
    /// Load the item into the next free slot.
    LibLoad(usize),
    LibDragStart(usize),
    /// The mouse came up over this slot while dragging a library item.
    LibDrop(usize),
    LibDragEnd,
    LibAddFolder,
    LibFolderPicked(PathBuf),
    LibRescan,
    /// A random sample from the slot's library category.
    Dice(usize),
    /// New audio for a slot, keeping its settings (the dice).
    Replaced(usize, Result<kick_core::SampleRef, String>),
    /// The mouse went down on "Drag to DAW".
    DragOutArm,
    ExportWav,
    /// The save dialog of `ExportWav` returned this path.
    ExportPicked(PathBuf),
    RevealExport,
    Undo,
    Redo,
    ToggleRollSamples,
    RndStyleNext,
    /// Off, Pitch, FX, Pitch + FX, Off...
    ChaosNext,
    /// CHAOS dice: only what CHAOS controls.
    ChaosRoll,
    /// Pick a kick to clone.
    CloneStart,
    CloneToggleAttack,
    /// The clone is done (`None`: the dialog was cancelled).
    Cloned(Option<Result<clone_ui::CloneResult, String>>),
}

impl UiData {
    /// Remembers the state before a change, for undo.
    fn record(&mut self) {
        let params = self.params.clone();
        let mut history = self
            .shared
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        history.record(|| Snapshot::capture(&params), std::time::Instant::now());
        (self.can_undo, self.can_redo) = (history.can_undo(), history.can_redo());
    }

    fn step_history(&mut self, redo: bool) {
        let current = Snapshot::capture(&self.params);
        let mut history = self
            .shared
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let target = if redo {
            history.redo(current)
        } else {
            history.undo(current)
        };
        (self.can_undo, self.can_redo) = (history.can_undo(), history.can_redo());
        drop(history);
        match target {
            Some(state) => {
                state.restore(&self.params, &*self.gui);
                self.export_status = if redo { "Redo" } else { "Undo" }.into();
            }
            None => {
                self.export_status = if redo {
                    "Nothing to redo"
                } else {
                    "Nothing to undo"
                }
                .into();
            }
        }
    }
}

impl Model for UiData {
    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        // Undo points: before any parameter gesture, and before actions that change the kick
        // without one (samples, presets, A/B, Randomise...).
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::BeginSetParameter(_)) {
                self.record();
            }
        });
        event.map(|e: &UiEvent, _| {
            if matches!(
                e,
                UiEvent::Loaded(..)
                    | UiEvent::Replaced(..)
                    | UiEvent::Remove(_)
                    | UiEvent::BounceSynth
                    | UiEvent::PhaseAlign
                    | UiEvent::PresetLoad(_)
                    | UiEvent::PresetStep(_)
                    | UiEvent::AbSelect(_)
                    | UiEvent::Randomise
                    | UiEvent::ChaosRoll
                    | UiEvent::FxMove(..)
                    | UiEvent::FxRemove(_)
                    | UiEvent::FxAdd(_)
                    | UiEvent::FxDrop(_)
                    | UiEvent::FxCycleDriveOversample
                    | UiEvent::Cloned(Some(Ok(_)))
            ) {
                self.record();
            }
        });
        event.map(|e, _| match e {
            UiEvent::ToggleRollSamples => self.roll_samples = !self.roll_samples,
            UiEvent::ChaosNext => {
                self.chaos = (self.chaos + 1) % 4;
            }
            UiEvent::ChaosRoll => preset_ui::chaos_roll(self),
            UiEvent::RndStyleNext => {
                self.rnd_style = (self.rnd_style + 1) % presets::STYLES.len();
            }
            UiEvent::Undo => self.step_history(false),
            UiEvent::Redo => self.step_history(true),
            UiEvent::Hit => self.shared.hit.store(true, Ordering::Relaxed),
            UiEvent::SetLoopBpm(bpm) => {
                self.loop_bpm = *bpm;
                self.shared.set_loop_bpm(*bpm);
            }
            UiEvent::ToggleLoop => {
                self.looping = !self.looping;
                self.shared.looping.store(self.looping, Ordering::Relaxed);
            }
            UiEvent::SetTab(tab) => {
                self.tab = *tab;
                self.browsing = false;
            }
            UiEvent::Select(s) => self.selected = *s,
            UiEvent::ToggleShowAll => self.show_all = !self.show_all,
            UiEvent::SetDisplay(mode) => self.display = *mode,
            UiEvent::Load(slot) => kick_tab::load_into(cx, self, *slot),
            UiEvent::Loaded(slot, result) => kick_tab::loaded(cx, self, *slot, result),
            UiEvent::Remove(slot) => kick_tab::remove(cx, self, *slot),
            UiEvent::PhaseAlign => kick_tab::phase_align(cx, self),
            UiEvent::BounceSynth => kick_tab::bounce_synth(cx, self),
            UiEvent::FxMove(place, dir) => fx_tab::move_module(cx, self, *place, *dir),
            UiEvent::FxRemove(place) => fx_tab::remove_module(cx, self, *place),
            UiEvent::FxAdd(m) => fx_tab::add_module(cx, self, *m),
            UiEvent::FxToggleAdding => self.fx_adding = !self.fx_adding,
            UiEvent::FxToggleClipPreview => self.clip_preview = !self.clip_preview,
            UiEvent::FxCycleDriveOversample => fx_tab::cycle_drive_oversample(cx, self),
            UiEvent::FxCycleQuality => fx_tab::cycle_quality(cx, self),
            UiEvent::CloneStart => clone_ui::start(cx, self),
            UiEvent::CloneToggleAttack => self.clone_attack = !self.clone_attack,
            UiEvent::Cloned(result) => clone_ui::done(cx, self, result),
            UiEvent::FxDragStart(m) => self.fx_drag = Some(*m),
            UiEvent::FxDrop(place) => fx_tab::drop_module(cx, self, *place),
            UiEvent::FxDragEnd => self.fx_drag = None,
            UiEvent::PresetStep(dir) => preset_ui::step(self, *dir),
            UiEvent::PresetLoad(i) => preset_ui::load(self, *i),
            UiEvent::PresetRescan => preset_ui::reload(self),
            UiEvent::PresetDelete(i) => preset_ui::delete(self, *i),
            UiEvent::ToggleBrowser => {
                self.browsing = !self.browsing;
                if self.browsing {
                    preset_ui::reload(self);
                }
            }
            UiEvent::BrowseCategory(c) => self.browse_category = c.clone(),
            UiEvent::AbSelect(side) => preset_ui::select_side(self, *side),
            UiEvent::Randomise => preset_ui::randomise(self),
            UiEvent::SaveStart => preset_ui::start_saving(self),
            UiEvent::SaveEdit(text) => self.save_name = text.clone(),
            UiEvent::SaveConfirm => preset_ui::save(self),
            UiEvent::SaveCancel => {
                self.saving = false;
                if let Some(i) = self.preset {
                    self.preset_category = self.presets[i].category.clone();
                }
            }
            UiEvent::ToggleLibrary => {
                self.show_library = !self.show_library;
                if self.show_library {
                    library_ui::reload(self);
                } else {
                    self.previewing = None;
                    self.shared.set_preview(None);
                }
            }
            UiEvent::LibSource(s) => {
                self.lib_source = *s;
                self.lib_category = None;
            }
            UiEvent::LibCategory(c) => self.lib_category = c.clone(),
            UiEvent::LibSearch(text) => self.lib_search = text.clone(),
            UiEvent::LibPreview(i) => library_ui::preview(cx, self, *i),
            UiEvent::LibPreviewReady(i, r) => library_ui::preview_ready(self, *i, r),
            UiEvent::LibFavourite(i) => library_ui::toggle_favourite(self, *i),
            UiEvent::LibLoad(i) => library_ui::load_into(cx, self, *i, None),
            UiEvent::LibDragStart(i) => self.lib_drag = Some(*i),
            UiEvent::LibDrop(slot) => {
                if let Some(i) = self.lib_drag.take() {
                    library_ui::load_into(cx, self, i, Some(*slot));
                }
            }
            UiEvent::LibDragEnd => self.lib_drag = None,
            UiEvent::LibAddFolder => library_ui::add_folder(cx),
            UiEvent::LibFolderPicked(dir) => library_ui::folder_picked(self, dir),
            UiEvent::LibRescan => library_ui::reload(self),
            UiEvent::Dice(slot) => library_ui::dice(cx, self, *slot),
            UiEvent::Replaced(slot, r) => kick_tab::replaced(cx, self, *slot, r),
            UiEvent::DragOutArm => export_ui::arm(cx, self),
            UiEvent::ExportWav => export_ui::save_as(cx, self),
            UiEvent::ExportPicked(path) => export_ui::picked(self, path),
            UiEvent::RevealExport => export_ui::reveal(self),
        });
        // Anything the library list shows may have changed.
        event.map(|e: &UiEvent, _| {
            if matches!(
                e,
                UiEvent::ToggleLibrary
                    | UiEvent::LibSource(_)
                    | UiEvent::LibCategory(_)
                    | UiEvent::LibSearch(_)
                    | UiEvent::LibFavourite(_)
                    | UiEvent::LibFolderPicked(_)
                    | UiEvent::LibRescan
            ) {
                self.lib_view += 1;
            }
        });
        // A drop target emits `FxDrop` as the mouse-up passes it; this ends the drag after
        // that (events are handled in order), wherever the mouse came up.
        event.map(|e: &WindowEvent, meta| {
            // Cmd/Ctrl+Z undo, Shift+Cmd/Ctrl+Z (or Ctrl+Y) redo.
            if let WindowEvent::KeyDown(code, _) = e {
                let m = *cx.modifiers();
                let command = m.contains(Modifiers::LOGO) || m.contains(Modifiers::CTRL);
                let typing = self.saving || cx.with_current(cx.focused(), |cx| cx.is_checked());
                if command && !typing {
                    match code {
                        Code::KeyZ if m.contains(Modifiers::SHIFT) => cx.emit(UiEvent::Redo),
                        Code::KeyZ => cx.emit(UiEvent::Undo),
                        Code::KeyY => cx.emit(UiEvent::Redo),
                        _ => {}
                    }
                    if matches!(code, Code::KeyZ | Code::KeyY) {
                        meta.consume();
                    }
                }
            }
            // Space plays the kick, unless a text field is being edited.
            if let WindowEvent::KeyDown(Code::Space, _) = e {
                let focused = cx.focused();
                let typing = self.saving || cx.with_current(focused, |cx| cx.is_checked());
                if !typing {
                    cx.emit(UiEvent::Hit);
                    // vizia also "presses" the focused button on Space key-up (the last
                    // clicked one, e.g. Loop): moving the focus away cancels that.
                    cx.with_current(Entity::root(), |cx| cx.focus());
                    meta.consume();
                }
            }
            if let WindowEvent::MouseMove(x, y) = e {
                export_ui::mouse_moved(cx, self, *x, *y);
            }
            if matches!(e, WindowEvent::MouseUp(MouseButton::Left)) {
                export_ui::mouse_up(cx, self);
                if self.fx_drag.is_some() {
                    cx.emit(UiEvent::FxDragEnd);
                }
                if self.lib_drag.is_some() {
                    cx.emit(UiEvent::LibDragEnd);
                }
            }
        });
    }
}

pub(crate) fn create(
    params: Arc<KickSurgeonParams>,
    shared: Arc<Shared>,
    editor_state: Arc<ViziaState>,
) -> Option<Box<dyn Editor>> {
    create_vizia_editor(editor_state, ViziaTheming::Custom, move |cx, gui| {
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
            loop_bpm: shared.loop_bpm(),
            tab: Tab::Synth,
            selected: Selected::Synth,
            show_all: false,
            display: DisplayMode::Waveform,
            message: String::new(),
            fx_adding: false,
            clip_preview: false,
            cloning: false,
            clone_attack: false,
            fx_drag: None,

            gui,
            presets: presets::all().into(),
            presets_version: 0,
            preset: None,
            preset_name: "Current kick".into(),
            preset_category: "CLICK TO BROWSE PRESETS".into(),
            ab_side: 0,
            ab: [None, None],
            browsing: false,
            browse_category: None,
            saving: false,
            save_name: String::new(),
            confirm_delete: None,

            show_library: false,
            library: library::factory_items().into(),
            lib_settings: library::Settings::default(),
            lib_version: 0,
            lib_view: 0,
            lib_source: LibSource::Factory,
            lib_category: None,
            lib_search: String::new(),
            lib_drag: None,
            previewing: None,

            drag_armed: None,
            last_export: None,
            export_status: String::new(),

            roll_samples: false,
            rnd_style: 0,
            chaos: 0,
            can_undo: shared.history.lock().is_ok_and(|h| h.can_undo()),
            can_redo: shared.history.lock().is_ok_and(|h| h.can_redo()),
        }
        .build(cx);

        let params = params.clone();
        VStack::new(cx, move |cx| {
            header(cx);
            tab_bar(cx);
            let params = params.clone();
            Binding::new(cx, UiData::browsing, move |cx, browsing| {
                if browsing.get(cx) {
                    preset_ui::browser_page(cx);
                    return;
                }
                let params = params.clone();
                Binding::new(cx, UiData::tab, move |cx, tab| match tab.get(cx) {
                    Tab::Kick => kick_tab::kick_page(cx, params.clone()),
                    Tab::Synth => synth_page(cx, params.clone()),
                    Tab::Fx => fx_tab::fx_page(cx, params.clone()),
                });
            });
            footer(cx);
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
                Label::new(cx, "Kick Surgeon").class("brand");
                Label::new(cx, concat!("BETA · v", env!("CARGO_PKG_VERSION"))).class("meta");
            })
            .width(Auto)
            .height(Auto)
            .row_between(Pixels(0.0));
        })
        .width(Auto)
        .col_between(Pixels(12.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        HStack::new(cx, preset_ui::preset_bar)
            .width(Stretch(1.0))
            .col_between(Pixels(8.0))
            .child_left(Stretch(1.0))
            .child_right(Stretch(1.0))
            .child_top(Stretch(1.0))
            .child_bottom(Stretch(1.0));
    })
    .class("header")
    .height(Pixels(48.0))
    .col_between(Pixels(12.0));
}

fn tab_bar(cx: &mut Context) {
    HStack::new(cx, |cx| {
        // The tabs in signal-flow order, with arrows: 1 Synth → 2 Layers → 3 FX → Out.
        HStack::new(cx, |cx| {
            for tab in [Tab::Synth, Tab::Kick, Tab::Fx] {
                Button::new(
                    cx,
                    move |cx| cx.emit(UiEvent::SetTab(tab)),
                    move |cx| {
                        VStack::new(cx, move |cx| {
                            Label::new(cx, tab.title());
                            Label::new(cx, UiData::params.map(move |p| tab.summary(p)))
                                .class("tab-sub");
                        })
                        .width(Auto)
                        .height(Auto)
                        .row_between(Pixels(0.0))
                    },
                )
                .class("tab")
                .toggle_class("selected", UiData::tab.map(move |t| *t == tab));
                Label::new(cx, "→").class("flow-arrow");
            }
            Label::new(cx, "Out").class("flow-out").tooltip(|cx| {
                Label::new(cx, "After the FX: output gain, then the plugin's output");
            });
        })
        .class("tablist")
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        Label::new(cx, UiData::tab.map(|t| t.tagline())).class("meta");
    })
    .height(Pixels(48.0))
    .col_between(Pixels(12.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

fn history_button(
    cx: &mut Context,
    label: &str,
    event: UiEvent,
    available: impl Lens<Target = bool>,
    tip: &'static str,
) {
    let redo = matches!(event, UiEvent::Redo);
    Label::new(cx, label)
        .class("chip-button")
        .class("button")
        .class("history")
        .toggle_class("off", available.map(|a| !a))
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| cx.emit(if redo { UiEvent::Redo } else { UiEvent::Undo }))
        .tooltip(move |cx| {
            Label::new(cx, tip);
        });
}

/// Bottom bar: the last action's result on the left, playback on the right.
fn footer(cx: &mut Context) {
    HStack::new(cx, |cx| {
        let mac = cfg!(target_os = "macos");
        history_button(
            cx,
            "↶ Undo",
            UiEvent::Undo,
            UiData::can_undo,
            if mac { "Undo (⌘Z)" } else { "Undo (Ctrl+Z)" },
        );
        history_button(
            cx,
            "↷ Redo",
            UiEvent::Redo,
            UiData::can_redo,
            if mac {
                "Redo (⇧⌘Z)"
            } else {
                "Redo (Ctrl+Y)"
            },
        );
        Label::new(cx, UiData::export_status)
            .class("meta")
            .class("export-status")
            .width(Stretch(1.0))
            .text_wrap(false);

        export_ui::drag_control(cx);
        export_ui::file_controls(cx);
        Element::new(cx).class("vrule");
        Label::new(cx, "SPACE = HIT")
            .class("meta")
            .class("key-hint");
        // Audition controls (not in the mockup: needed to hear the kick without MIDI).
        Button::new(cx, |cx| cx.emit(UiEvent::Hit), |cx| Label::new(cx, "Hit"))
            .class("audition")
            .class("primary")
            .tooltip(|cx| {
                Label::new(cx, "Play one kick (Space)");
            });
        Button::new(
            cx,
            |cx| cx.emit(UiEvent::ToggleLoop),
            |cx| Label::new(cx, "Loop"),
        )
        .class("audition")
        .toggle_class("on", UiData::looping)
        .tooltip(|cx| {
            Label::new(cx, "A kick on every beat");
        });
        BpmField::new(cx, UiData::loop_bpm, LOOP_BPM, |cx, bpm| {
            cx.emit(UiEvent::SetLoopBpm(bpm))
        })
        .cursor(CursorIcon::NsResize)
        .tooltip(|cx| {
            Label::new(
                cx,
                "Loop tempo: drag up/down (Shift: fine), scroll, double-click for 128",
            );
        });
    })
    .class("footer")
    .height(Pixels(36.0))
    .col_between(Pixels(12.0))
    .child_top(Stretch(1.0))
    .child_bottom(Stretch(1.0));
}

// ---------------------------------------------------------------- synth tab

fn synth_page(cx: &mut Context, params: Arc<KickSurgeonParams>) {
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

fn display(cx: &mut Context, params: Arc<KickSurgeonParams>) {
    VStack::new(cx, move |cx| {
        HStack::new(cx, |cx| {
            for (mode, name) in [
                (DisplayMode::Waveform, "Waveform"),
                (DisplayMode::Spectrum, "Spectrum"),
                (DisplayMode::Envelopes, "Envelopes"),
            ] {
                Label::new(cx, name)
                    .class("chip")
                    .class("button")
                    .toggle_class("on", UiData::display.map(move |d| *d == mode))
                    .cursor(CursorIcon::Hand)
                    .on_press(move |cx| cx.emit(UiEvent::SetDisplay(mode)));
            }
            Element::new(cx).width(Pixels(8.0));
            clone_ui::controls(cx);
            Element::new(cx).width(Stretch(1.0));
            Binding::new(cx, UiData::display, |cx, mode| {
                let legends: &[(Rgb, &str)] = match mode.get(cx) {
                    DisplayMode::Waveform => &[
                        (theme::BLUE, "KICK"),
                        (theme::PURPLE, "RUMBLE"),
                        (theme::PINK, "PITCH ENV"),
                    ],
                    DisplayMode::Spectrum => &[
                        (theme::GREEN, "LIVE"),
                        (theme::TEXT, "KICK"),
                        (theme::YELLOW, "CLICK"),
                        (theme::BLUE, "BODY"),
                        (theme::PURPLE, "RUMBLE"),
                        (theme::PINK, "PITCH"),
                    ],
                    DisplayMode::Envelopes => &[
                        (theme::TEXT, "KICK"),
                        (theme::YELLOW, "CLICK"),
                        (theme::BLUE, "BODY"),
                        (theme::PURPLE, "RUMBLE"),
                        (theme::PINK, "PITCH ENV"),
                    ],
                };
                HStack::new(cx, |cx| {
                    for &(color, text) in legends {
                        legend(cx, color, text);
                    }
                })
                .width(Auto)
                .child_top(Stretch(1.0))
                .child_bottom(Stretch(1.0));
            });
            Label::new(
                cx,
                UiData::params.map(|p| {
                    let (note, cents) = note_name(p.tuned_end_hz());
                    format!(
                        "{note}{cents} · {:.1} Hz · {:.0} ms",
                        p.tuned_end_hz(),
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

        let shown = params.clone();
        Binding::new(cx, UiData::display, move |cx, mode| {
            let mode = mode.get(cx);
            let shared = UiData::shared.get(cx);
            let view = Waveform::new(cx, shown.clone(), shared, mode, |cx| cx.emit(UiEvent::Hit))
                .tooltip(|cx| {
                    Label::new(cx, "Click to play the kick");
                })
                .width(Stretch(1.0))
                .height(Stretch(1.0));
            if mode == DisplayMode::Spectrum {
                // The live analyser redraws whenever audio has been processed.
                view.bind(UiData::shared.map(|s| s.scope.written()), |mut h, _| {
                    h.needs_redraw()
                });
            }
        });

        // Axis: time (0, then six equal divisions of the window) or frequency (half decades).
        Binding::new(cx, UiData::display, |cx, mode| {
            let spectrum = mode.get(cx) == DisplayMode::Spectrum;
            HStack::new(cx, move |cx| {
                for i in 0..=6 {
                    if i > 0 {
                        Element::new(cx).width(Stretch(1.0));
                    }
                    if spectrum {
                        Label::new(cx, waveform::SPECTRUM_LABELS[i]).class("meta");
                        continue;
                    }
                    Label::new(
                        cx,
                        UiData::params.map(move |p| {
                            let ms =
                                waveform::window_seconds(p.decay_ms.value()) * 1000.0 * i as f32
                                    / 6.0;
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
        });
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
        HStack::new(cx, |cx| {
            Label::new(cx, "LAYER MIX").class("meta");
            Element::new(cx).width(Stretch(1.0));
            kick_tab::bounce_chip(cx);
        })
        .height(Auto)
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));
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

type ParamsRef<P> = fn(&Arc<KickSurgeonParams>) -> &P;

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
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    ParamWidgetBase::make_lens(UiData::params, param, |p| p.value())
}

/// Flips a boolean parameter as one host automation gesture.
fn flip<F>(cx: &mut EventContext, param: F)
where
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam,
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
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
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
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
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

/// Segmented control bound to an enum parameter. `extra` adds dimmed options that a later
/// milestone brings (shown, not selectable).
fn enum_segmented<E, F>(cx: &mut Context, param: F, extra: &[(&str, &str)])
where
    E: Enum + PartialEq + 'static,
    F: Fn(&Arc<KickSurgeonParams>) -> &EnumParam<E> + Copy + Send + Sync + 'static,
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
fn toggle_chip<'a, F>(cx: &'a mut Context, text: &str, param: F) -> Handle<'a, Label>
where
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
{
    Label::new(cx, text)
        .class("seg")
        .class("toggle")
        .toggle_class("on", on_lens(param))
        .cursor(CursorIcon::Hand)
        .on_press(move |cx| flip(cx, param))
}

/// A synth layer panel: header with power switch, then its controls (dimmed when off).
fn layer_panel<F>(
    cx: &mut Context,
    name: &str,
    color: Rgb,
    power: F,
    content: impl FnOnce(&mut Context),
) where
    F: Fn(&Arc<KickSurgeonParams>) -> &BoolParam + Copy + Send + Sync + 'static,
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
            tune_row(cx);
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

/// The kick's note (the body's end pitch): one semitone down or up with the arrows (Shift: one
/// cent), and Snap to keep it on the nearest semitone.
fn tune_row(cx: &mut Context) {
    HStack::new(cx, |cx| {
        Label::new(cx, "Note").class("tune-label");
        for (text, dir) in [("◀", -1.0f32), ("▶", 1.0)] {
            if dir > 0.0 {
                Label::new(
                    cx,
                    UiData::params.map(|p| {
                        let (note, cents) = note_name(p.tuned_end_hz());
                        format!("{note}{cents}")
                    }),
                )
                .class("tune-note")
                .tooltip(|cx| {
                    Label::new(
                        cx,
                        "The kick's note (End pitch). Type a note on the End knob in the host: F1, A#0 +20",
                    );
                });
            }
            Label::new(cx, text)
                .class("seg")
                .class("toggle")
                .class("tune-step")
                .cursor(CursorIcon::Hand)
                .on_press(move |cx| {
                    let fine = cx.modifiers().contains(Modifiers::SHIFT);
                    tune_step(cx, dir, fine);
                })
                .tooltip(move |cx| {
                    Label::new(
                        cx,
                        if dir < 0.0 {
                            "One semitone down · Shift: one cent"
                        } else {
                            "One semitone up · Shift: one cent"
                        },
                    );
                });
        }
        toggle_chip(cx, "Snap", |p| &p.tune_snap).tooltip(|cx| {
            Label::new(cx, "Keep the kick on the nearest semitone");
        });
    })
    .class("segmented")
    .class("bare")
    .class("tune-row");
}

/// Moves the body's end pitch: to the next semitone in `dir` (landing on the note), or by one
/// cent when `fine`.
fn tune_step(cx: &mut EventContext, dir: f32, fine: bool) {
    let params = UiData::params.get(cx);
    let p = &params.end_hz;
    let midi = tuning::midi_of(params.tuned_end_hz());
    let target = if fine {
        midi + dir * 0.01
    } else {
        let nearest = midi.round();
        // Off the note: the first step lands on the note in that direction.
        if (midi - nearest).abs() > 0.005 && (nearest - midi).signum() == dir {
            nearest
        } else {
            nearest + dir
        }
    };
    let hz = tuning::hz_of(target).clamp(20.0, 200.0);
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, hz).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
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

// ---------------------------------------------------------------- helpers

/// A knob with its name and current value underneath.
fn knob<'a, P, F>(cx: &'a mut Context, name: &str, param: F, color: Rgb) -> Handle<'a, VStack>
where
    P: Param + 'static,
    F: Fn(&Arc<KickSurgeonParams>) -> &P + Copy + 'static,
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
    .child_right(Stretch(1.0))
}

#[cfg(test)]
mod tests {
    use super::Tab;
    use crate::KickSurgeonParams;

    #[test]
    fn tab_summaries_describe_the_default_kick() {
        let p = KickSurgeonParams::default();
        let synth = Tab::Synth.summary(&p);
        assert!(synth.contains("Body"), "{synth}");
        assert_eq!(Tab::Kick.summary(&p), "synth only");
        let fx = Tab::Fx.summary(&p);
        assert!(
            fx.ends_with(" on") || fx == "nothing on" || fx == "bypassed",
            "{fx}"
        );
    }
}
