//! Presets in the editor: the header's browser bar (‹ name ›, A/B, Randomise, Save), the save
//! field, and the preset browser page that opens in place of the tab content.

use nih_plug::prelude::PluginState;
use nih_plug_vizia::vizia::prelude::*;

use super::{UiData, UiEvent};
use crate::presets::{self, Preset};

/// What one A/B side holds while the other is showing.
#[derive(Debug, Clone)]
pub struct AbSide {
    state: PluginState,
    name: String,
    category: String,
    index: Option<usize>,
}

/// Grid columns of the browser.
const COLUMNS: usize = 4;

// ---------------------------------------------------------------- actions

fn show(data: &mut UiData, name: &str, category: &str, index: Option<usize>) {
    data.preset = index;
    data.preset_name = name.to_string();
    data.preset_category = category.to_string();
}

pub fn load(data: &mut UiData, index: usize) {
    let Some(p) = data.presets.get(index).cloned() else {
        return;
    };
    data.gui.set_state(p.state.clone());
    show(data, &p.name, &p.category, Some(index));
}

/// The next (`+1`) or previous (`-1`) preset, wrapping; within the browser's category if one
/// is picked.
pub fn step(data: &mut UiData, dir: i32) {
    let candidates: Vec<usize> = (0..data.presets.len())
        .filter(|&i| {
            data.browse_category
                .as_ref()
                .is_none_or(|c| data.presets[i].category == *c)
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let pos = data
        .preset
        .and_then(|i| candidates.iter().position(|&c| c == i));
    let n = candidates.len() as i32;
    let next = match pos {
        Some(p) => (p as i32 + dir).rem_euclid(n),
        None if dir < 0 => n - 1,
        None => 0,
    };
    load(data, candidates[next as usize]);
}

/// Shows A or B. The side being left keeps the current sound; a side never used starts as a
/// copy of the other.
pub fn select_side(data: &mut UiData, side: usize) {
    if side == data.ab_side || side > 1 {
        return;
    }
    let current = AbSide {
        state: presets::as_preset(data.gui.get_state()),
        name: data.preset_name.clone(),
        category: data.preset_category.clone(),
        index: data.preset,
    };
    data.ab[data.ab_side] = Some(current.clone());
    data.ab_side = side;
    match data.ab[side].clone() {
        Some(other) => {
            data.gui.set_state(other.state);
            show(data, &other.name, &other.category, other.index);
        }
        None => data.ab[side] = Some(current),
    }
}

/// Randomise; with "+ Samples" on, the unlocked slots get new samples in the same state
/// change (so it is one step, and a state applied later by the host cannot undo it).
pub fn randomise(data: &mut UiData) {
    let mut state = presets::as_preset(data.gui.get_state());
    let style = &presets::STYLES[data.rnd_style];
    presets::randomise(&mut state, style, &mut fastrand::Rng::new());
    let mut note = "LOCKED LAYERS KEPT";
    if data.roll_samples {
        let (rolled, errors) = super::library_ui::rolled_samples(data);
        presets::replace_samples(&mut state, &rolled);
        if let Some(e) = errors.first() {
            data.message = e.clone();
        }
        note = "NEW SAMPLES · LOCKED LAYERS KEPT";
    }
    let chaos = chaos_of(data);
    presets::chaos(&mut state, chaos, &mut fastrand::Rng::new());
    if chaos.any() {
        note = if data.roll_samples {
            "NEW SAMPLES · CHAOS · LOCKED LAYERS KEPT"
        } else {
            "CHAOS · LOCKED LAYERS KEPT"
        };
    }
    data.gui.set_state(state);
    let name = match data.rnd_style {
        0 => "Randomised".to_string(),
        _ => format!("Randomised · {}", style.name),
    };
    show(data, &name, note, None);
}

fn chaos_of(data: &UiData) -> presets::Chaos {
    chaos_from(data.chaos)
}

fn chaos_from(bits: u8) -> presets::Chaos {
    presets::Chaos {
        pitch: bits & 1 != 0,
        fx: bits & 2 != 0,
    }
}

/// CHAOS dice: rolls only what CHAOS controls, the rest of the kick stays.
pub fn chaos_roll(data: &mut UiData) {
    let chaos = chaos_of(data);
    if !chaos.any() {
        data.message = "Turn CHAOS on first (Pitch, FX or both)".into();
        return;
    }
    let mut state = presets::as_preset(data.gui.get_state());
    presets::chaos(&mut state, chaos, &mut fastrand::Rng::new());
    data.gui.set_state(state);
    data.message = format!("CHAOS dice · {}", chaos.label());
}

pub fn start_saving(data: &mut UiData) {
    data.save_name = match data.preset {
        // Saving over a factory preset would only shadow it: suggest a new name.
        Some(i) if data.presets[i].path.is_none() => format!("{} (edit)", data.preset_name),
        _ => data.preset_name.clone(),
    };
    data.saving = true;
}

pub fn save(data: &mut UiData) {
    let Some(dir) = presets::user_dir() else {
        data.preset_category = "NO PRESET FOLDER".into();
        data.saving = false;
        return;
    };
    match presets::write(&dir, &data.save_name, &data.gui.get_state()) {
        Ok(saved) => {
            reload(data);
            let index = data.presets.iter().position(|p| p.path == saved.path);
            show(data, &saved.name, presets::USER, index);
            data.saving = false;
        }
        // Stay in the field so the name can be fixed.
        Err(err) => data.preset_category = err.to_uppercase(),
    }
}

/// Deletes a user preset's file. The first click asks, the second deletes.
pub fn delete(data: &mut UiData, index: usize) {
    if data.confirm_delete != Some(index) {
        data.confirm_delete = Some(index);
        return;
    }
    data.confirm_delete = None;
    let Some(path) = data.presets.get(index).and_then(|p| p.path.clone()) else {
        return;
    };
    if let Err(e) = std::fs::remove_file(&path) {
        data.preset_category = format!("COULD NOT DELETE: {e}").to_uppercase();
        return;
    }
    if data.preset == Some(index) {
        // The sound stays; it just is not that preset any more.
        data.preset = None;
        data.preset_category = "DELETED · SAVE TO KEEP".into();
    }
    reload(data);
}

/// Re-reads the user folder.
pub fn reload(data: &mut UiData) {
    let current = data.preset.and_then(|i| data.presets.get(i)).cloned();
    data.presets = presets::all().into();
    data.preset = current.and_then(|c| {
        data.presets
            .iter()
            .position(|p| p.name == c.name && p.category == c.category)
    });
    data.presets_version += 1;
    data.confirm_delete = None;
}

// ---------------------------------------------------------------- header

pub fn preset_bar(cx: &mut Context) {
    Binding::new(cx, UiData::saving, |cx, saving| {
        if saving.get(cx) {
            save_bar(cx);
        } else {
            browse_bar(cx);
        }
    });
}

fn browse_bar(cx: &mut Context) {
    Label::new(cx, "‹")
        .class("round")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::PresetStep(-1)))
        .tooltip(|cx| {
            Label::new(cx, "Previous preset");
        });
    VStack::new(cx, |cx| {
        Label::new(cx, UiData::preset_name).class("preset-name");
        Label::new(cx, UiData::preset_category).class("meta");
    })
    .class("preset")
    .toggle_class("open", UiData::browsing)
    .cursor(CursorIcon::Hand)
    .on_press(|cx| cx.emit(UiEvent::ToggleBrowser))
    .tooltip(|cx| {
        Label::new(cx, "Browse presets");
    });
    Label::new(cx, "›")
        .class("round")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::PresetStep(1)))
        .tooltip(|cx| {
            Label::new(cx, "Next preset");
        });
    HStack::new(cx, |cx| {
        for (side, name) in [(0, "A"), (1, "B")] {
            Label::new(cx, name)
                .class("ab")
                .toggle_class("on", UiData::ab_side.map(move |s| *s == side))
                .cursor(CursorIcon::Hand)
                .on_press(move |cx| cx.emit(UiEvent::AbSelect(side)));
        }
    })
    .class("ab-group")
    .tooltip(|cx| {
        Label::new(cx, "Two sounds to compare: each side remembers its own");
    });
    Label::new(cx, "Randomise")
        .class("chip-button")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::Randomise))
        .tooltip(|cx| {
            Label::new(
                cx,
                "New synth, FX and slot settings · layers with L (lock) on are kept",
            );
        });
    Label::new(
        cx,
        UiData::rnd_style.map(|i| format!("{} ›", presets::STYLES[*i].name)),
    )
    .class("chip-button")
    .class("button")
    .class("style-chip")
    .toggle_class("on", UiData::rnd_style.map(|i| *i > 0))
    .cursor(CursorIcon::Hand)
    .on_press(|cx| cx.emit(UiEvent::RndStyleNext))
    .tooltip(|cx| {
        VStack::new(cx, |cx| {
            Label::new(cx, "Randomise style · click for the next one");
            for style in presets::STYLES {
                Label::new(cx, &format!("{}: {}", style.name, style.about));
            }
        })
        .height(Auto)
        .width(Auto);
    });
    Label::new(
        cx,
        UiData::chaos.map(|b| match *b {
            0 => "Chaos".to_string(),
            3 => "Chaos · Both".to_string(),
            b => format!("Chaos · {}", chaos_from(b).label()),
        }),
    )
    .class("chip-button")
    .class("button")
    .class("chaos-chip")
    .toggle_class("on", UiData::chaos.map(|b| *b != 0))
    .cursor(CursorIcon::Hand)
    .on_press(|cx| cx.emit(UiEvent::ChaosNext))
    .tooltip(|cx| {
        VStack::new(cx, |cx| {
            Label::new(
                cx,
                "CHAOS: extra rolls on top of Randomise · click: Off, Pitch, FX, both",
            );
            Label::new(cx, "Pitch: every unlocked sample slot -3 to +3 semitones");
            Label::new(
                cx,
                "FX: the chain's modules in a new order (a Limiter stays last), new settings",
            );
        })
        .height(Auto)
        .width(Auto);
    });
    Label::new(cx, "↻")
        .class("round")
        .class("button")
        .class("chaos-roll")
        .toggle_class("off", UiData::chaos.map(|b| *b == 0))
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::ChaosRoll))
        .tooltip(|cx| {
            Label::new(
                cx,
                "CHAOS dice: rolls only what CHAOS controls, the rest of the kick stays",
            );
        });
    Label::new(cx, "+ Samples")
        .class("chip-button")
        .class("button")
        .toggle_class("on", UiData::roll_samples)
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::ToggleRollSamples))
        .tooltip(|cx| {
            Label::new(
                cx,
                "Randomise also picks new samples for the unlocked slots, each from its own \
                 library category, without repeats",
            );
        });
    Label::new(cx, "Save")
        .class("chip-button")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::SaveStart))
        .tooltip(|cx| {
            Label::new(cx, "Save as a user preset (samples included)");
        });
}

fn save_bar(cx: &mut Context) {
    let field = Textbox::new(cx, UiData::save_name)
        .class("preset-input")
        .on_edit(|cx, text| cx.emit(UiEvent::SaveEdit(text)))
        .on_submit(|cx, _, enter| {
            if enter {
                cx.emit(UiEvent::SaveConfirm);
            }
        })
        .entity();
    // Ready to type, with the suggested name selected.
    for e in [TextEvent::StartEdit, TextEvent::SelectAll] {
        cx.emit_custom(Event::new(e).target(field).origin(field));
    }
    Label::new(cx, UiData::preset_category)
        .class("meta")
        .width(Pixels(110.0));
    Label::new(cx, "Save")
        .class("chip-button")
        .class("primary")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::SaveConfirm));
    Label::new(cx, "Cancel")
        .class("chip-button")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::SaveCancel));
}

// ---------------------------------------------------------------- browser page

pub fn browser_page(cx: &mut Context) {
    VStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            Label::new(cx, "Presets").class("panel-title");
            Label::new(
                cx,
                UiData::presets.map(|p| {
                    let user = p.iter().filter(|p| p.path.is_some()).count();
                    format!("{} FACTORY · {user} USER", p.len() - user)
                }),
            )
            .class("meta");
            Element::new(cx).width(Stretch(1.0));
            let folder = presets::user_dir()
                .map(|d| d.display().to_string())
                .unwrap_or_default();
            Label::new(cx, &format!("USER PRESETS IN {folder}"))
                .class("meta")
                .class("folder");
            Label::new(cx, "Rescan")
                .class("small-button")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::PresetRescan));
            Label::new(cx, "Done")
                .class("small-button")
                .class("primary")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::ToggleBrowser));
        })
        .height(Pixels(28.0))
        .col_between(Pixels(12.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        Binding::new(cx, UiData::presets_version, |cx, _| {
            let presets = UiData::presets.get(cx);
            HStack::new(cx, move |cx| {
                categories(cx, &presets);
                let presets = presets.clone();
                Binding::new(cx, UiData::browse_category, move |cx, category| {
                    grid(cx, &presets, category.get(cx));
                });
            })
            .col_between(Pixels(16.0));
        });
    })
    .class("panel")
    .class("browser")
    .row_between(Pixels(14.0));
}

fn delete_button(cx: &mut Context, index: usize) {
    Label::new(
        cx,
        UiData::confirm_delete.map(move |c| if *c == Some(index) { "Delete?" } else { "×" }),
    )
    .class("mini-button")
    .class("delete")
    .toggle_class(
        "confirm",
        UiData::confirm_delete.map(move |c| *c == Some(index)),
    )
    .cursor(CursorIcon::Hand)
    .on_press(move |cx| cx.emit(UiEvent::PresetDelete(index)))
    .tooltip(|cx| {
        Label::new(cx, "Delete this user preset (click twice)");
    });
}

fn categories(cx: &mut Context, all: &[Preset]) {
    VStack::new(cx, |cx| {
        let mut entries: Vec<(Option<String>, String, usize)> =
            vec![(None, "All".into(), all.len())];
        for c in presets::categories(all) {
            let n = all.iter().filter(|p| p.category == c).count();
            entries.push((Some(c.clone()), c, n));
        }
        if !entries
            .iter()
            .any(|(c, ..)| c.as_deref() == Some(presets::USER))
        {
            entries.push((Some(presets::USER.into()), presets::USER.into(), 0));
        }
        for (key, name, n) in entries {
            let selected = key.clone();
            HStack::new(cx, move |cx| {
                Label::new(cx, &name).width(Stretch(1.0));
                Label::new(cx, &n.to_string()).class("meta");
            })
            .class("category")
            .toggle_class("on", UiData::browse_category.map(move |c| *c == selected))
            .cursor(CursorIcon::Hand)
            .on_press(move |cx| cx.emit(UiEvent::BrowseCategory(key.clone())));
        }
    })
    .width(Pixels(200.0))
    .row_between(Pixels(4.0));
}

fn grid(cx: &mut Context, all: &[Preset], category: Option<String>) {
    let shown: Vec<(usize, String, String, bool)> = all
        .iter()
        .enumerate()
        .filter(|(_, p)| category.as_ref().is_none_or(|c| p.category == *c))
        .map(|(i, p)| (i, p.name.clone(), p.category.clone(), p.path.is_some()))
        .collect();
    ScrollView::new(cx, 0.0, 0.0, false, true, move |cx| {
        VStack::new(cx, |cx| {
            if shown.is_empty() {
                Label::new(cx, "No presets here yet: Save puts the current kick here.")
                    .class("meta");
            }
            for row in shown.chunks(COLUMNS) {
                HStack::new(cx, |cx| {
                    for (index, name, category, user) in row.iter().cloned() {
                        // The text area loads; the delete button sits beside it, so
                        // each gets its own clicks.
                        HStack::new(cx, |cx| {
                            VStack::new(cx, |cx| {
                                Label::new(cx, &name).class("strong");
                                Label::new(cx, &category.to_uppercase()).class("meta");
                            })
                            .class("click")
                            .class("tile-main")
                            .cursor(CursorIcon::Hand)
                            .on_press(move |cx| cx.emit(UiEvent::PresetLoad(index)));
                            if user {
                                delete_button(cx, index);
                            }
                        })
                        .class("preset-tile")
                        .toggle_class("on", UiData::preset.map(move |p| *p == Some(index)));
                    }
                    for _ in row.len()..COLUMNS {
                        Element::new(cx).class("preset-tile").class("filler");
                    }
                })
                .height(Auto)
                .col_between(Pixels(10.0));
            }
        })
        .height(Auto)
        .row_between(Pixels(10.0))
        .child_right(Pixels(12.0));
    })
    .width(Stretch(1.0))
    .height(Stretch(1.0));
}
