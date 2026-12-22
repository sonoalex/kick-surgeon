//! Kick tab: the sample library panel (in place of the inspector). Search, Factory / My
//! samples / Favourites, categories, preview, favourites, and drag onto a slot.

use nih_plug_vizia::vizia::prelude::*;
use std::path::PathBuf;
use std::sync::Arc;

use super::{UiData, UiEvent};
use crate::library::{self, Item, Settings};

/// Which part of the library is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Data)]
pub enum LibSource {
    Factory,
    Mine,
    Favourites,
}

/// Category chips per line.
const CHIPS_PER_LINE: usize = 3;

/// Indices of the items to list, in order.
pub fn visible(
    items: &[Item],
    settings: &Settings,
    source: LibSource,
    category: Option<&str>,
    search: &str,
) -> Vec<usize> {
    let words: Vec<String> = search
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .collect();
    (0..items.len())
        .filter(|&i| {
            let item = &items[i];
            let in_source = match source {
                LibSource::Factory => item.is_factory(),
                LibSource::Mine => !item.is_factory(),
                LibSource::Favourites => settings.favourites.contains(&item.key()),
            };
            let text = format!("{} {}", item.name, item.category).to_lowercase();
            in_source
                && category.is_none_or(|c| item.category == c)
                && words.iter().all(|w| text.contains(w))
        })
        .collect()
}

/// Categories of a source, in order of first appearance.
fn categories(items: &[Item], settings: &Settings, source: LibSource) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in visible(items, settings, source, None, "") {
        if !out.contains(&items[i].category) {
            out.push(items[i].category.clone());
        }
    }
    out
}

// ---------------------------------------------------------------- actions

pub fn reload(data: &mut UiData) {
    data.lib_settings = Settings::load();
    data.library = library::all_items(&data.lib_settings).into();
    data.lib_version += 1;
}

/// Plays an item (rendered or decoded off the GUI thread), or stops it if it is playing.
pub fn preview(cx: &mut EventContext, data: &mut UiData, index: usize) {
    if data.previewing == Some(index) {
        data.previewing = None;
        data.shared.set_preview(None);
        return;
    }
    let Some(item) = data.library.get(index).cloned() else {
        return;
    };
    data.previewing = Some(index);
    cx.spawn(move |proxy| {
        let _ = proxy.emit(UiEvent::LibPreviewReady(index, item.load()));
    });
}

pub fn preview_ready(
    data: &mut UiData,
    index: usize,
    result: &Result<kick_core::SampleRef, String>,
) {
    // Another item was clicked meanwhile.
    if data.previewing != Some(index) {
        return;
    }
    match result {
        Ok(sample) => data.shared.set_preview(Some(sample.clone())),
        Err(e) => {
            data.previewing = None;
            data.message = e.clone();
        }
    }
}

pub fn toggle_favourite(data: &mut UiData, index: usize) {
    let Some(item) = data.library.get(index) else {
        return;
    };
    let key = item.key();
    if !data.lib_settings.favourites.remove(&key) {
        data.lib_settings.favourites.insert(key);
    }
    if let Err(e) = data.lib_settings.save() {
        data.message = format!("Could not save favourites: {e}");
    }
    data.lib_version += 1;
}

/// Loads a library item into `slot` (fresh slot settings), off the GUI thread.
pub fn load_into(cx: &mut EventContext, data: &mut UiData, index: usize, slot: Option<usize>) {
    let Some(item) = data.library.get(index).cloned() else {
        return;
    };
    let target = slot.or_else(|| {
        data.params
            .samples
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .first_free()
    });
    let Some(target) = target else {
        data.message = "All 12 slots are in use: drop onto a slot to replace it.".into();
        return;
    };
    cx.spawn(move |proxy| {
        let _ = proxy.emit(UiEvent::Loaded(target, item.load()));
    });
}

/// The per-slot dice: another sample from the same library category, keeping the slot's
/// settings.
pub fn dice(cx: &mut EventContext, data: &mut UiData, slot: usize) {
    let current = data
        .params
        .samples
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .slots[slot]
        .as_ref()
        .map(|s| s.name.clone());
    let Some(item) = roll(data, current.as_deref()) else {
        return;
    };
    cx.spawn(move |proxy| {
        let _ = proxy.emit(UiEvent::Replaced(slot, item.load()));
    });
}

/// A library item for a slot holding `current`, from the plugin's no-repeat roller.
fn roll(data: &UiData, current: Option<&str>) -> Option<Item> {
    let mut roller = data.shared.roller.lock().unwrap_or_else(|e| e.into_inner());
    library::dice(
        &data.library,
        current,
        &mut roller,
        &mut fastrand::Rng::new(),
    )
    .cloned()
}

/// Randomise with "+ Samples": a new sample for every loaded slot without L (lock), each
/// from its own category (loaded here, so the whole roll goes into one state change).
pub fn rolled_samples(data: &UiData) -> (Vec<(usize, kick_core::SampleRef)>, Vec<String>) {
    let names: Vec<(usize, String)> = {
        let bank = data
            .params
            .samples
            .read()
            .unwrap_or_else(|e| e.into_inner());
        bank.slots
            .iter()
            .enumerate()
            .filter(|(i, _)| !data.params.slots[*i].lock.value())
            .filter_map(|(i, s)| s.as_ref().map(|s| (i, s.name.clone())))
            .collect()
    };
    let mut rolled = Vec::new();
    let mut errors = Vec::new();
    for (slot, name) in names {
        if let Some(item) = roll(data, Some(&name)) {
            match item.load() {
                Ok(sample) => rolled.push((slot, sample)),
                Err(e) => errors.push(e),
            }
        }
    }
    (rolled, errors)
}

pub fn add_folder(cx: &mut EventContext) {
    #[cfg(target_os = "macos")]
    {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Add a sample folder to the library")
            .pick_folder();
        cx.spawn(move |proxy| {
            if let Some(dir) = super::kick_tab::block_on(dialog) {
                let _ = proxy.emit(UiEvent::LibFolderPicked(dir.path().to_path_buf()));
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    cx.spawn(move |proxy| {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Add a sample folder to the library")
            .pick_folder()
        {
            let _ = proxy.emit(UiEvent::LibFolderPicked(dir));
        }
    });
}

pub fn folder_picked(data: &mut UiData, dir: &PathBuf) {
    if !data.lib_settings.roots().contains(dir) {
        data.lib_settings.folders.push(dir.clone());
        if let Err(e) = data.lib_settings.save() {
            data.message = format!("Could not save the folder list: {e}");
        }
    }
    data.lib_source = LibSource::Mine;
    data.lib_category = None;
    let settings = data.lib_settings.clone();
    data.library = library::all_items(&settings).into();
    data.lib_version += 1;
}

// ---------------------------------------------------------------- view

pub fn library_panel(cx: &mut Context) {
    VStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            Label::new(cx, "Library").class("inspector-title");
            Element::new(cx).width(Stretch(1.0));
            Label::new(cx, "DRAG ONTO A SLOT").class("meta");
            Label::new(cx, "×")
                .class("mini-button")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::ToggleLibrary))
                .tooltip(|cx| {
                    Label::new(cx, "Back to the inspector");
                });
        })
        .height(Pixels(24.0))
        .col_between(Pixels(8.0))
        .child_top(Stretch(1.0))
        .child_bottom(Stretch(1.0));

        Textbox::new(cx, UiData::lib_search)
            .class("lib-search")
            .on_edit(|cx, text| cx.emit(UiEvent::LibSearch(text)))
            .placeholder("Search")
            .width(Stretch(1.0));

        HStack::new(cx, |cx| {
            for (source, name) in [
                (LibSource::Factory, "Factory"),
                (LibSource::Mine, "My samples"),
                (LibSource::Favourites, "★"),
            ] {
                Label::new(cx, name)
                    .class("seg")
                    .class("choice")
                    .toggle_class("on", UiData::lib_source.map(move |s| *s == source))
                    .cursor(CursorIcon::Hand)
                    .on_press(move |cx| cx.emit(UiEvent::LibSource(source)));
            }
        })
        .class("segmented");

        Binding::new(cx, UiData::lib_version, |cx, _| {
            Binding::new(cx, UiData::lib_source, |cx, source| {
                let source = source.get(cx);
                let items = UiData::library.get(cx);
                let settings = UiData::lib_settings.get(cx);
                category_chips(cx, categories(&items, &settings, source));
            });
        });

        // `lib_view` changes with the items, source, category or search.
        Binding::new(cx, UiData::lib_view, |cx, _| {
            let source = UiData::lib_source.get(cx);
            let category = UiData::lib_category.get(cx);
            let search = UiData::lib_search.get(cx);
            let items = UiData::library.get(cx);
            let settings = UiData::lib_settings.get(cx);
            let shown = visible(&items, &settings, source, category.as_deref(), &search);
            item_list(cx, items, &settings, shown, source);
        });

        Binding::new(cx, UiData::lib_source, |cx, source| {
            if source.get(cx) == LibSource::Mine {
                footer(cx);
            }
        });
    })
    .class("panel")
    .class("library")
    .width(Pixels(340.0))
    .child_space(Pixels(16.0))
    .row_between(Pixels(10.0));
}

fn category_chips(cx: &mut Context, cats: Vec<String>) {
    let mut entries: Vec<(Option<String>, String)> = vec![(None, "All".into())];
    entries.extend(cats.into_iter().map(|c| (Some(c.clone()), c)));
    VStack::new(cx, |cx| {
        for line in entries.chunks(CHIPS_PER_LINE) {
            HStack::new(cx, |cx| {
                for (key, name) in line {
                    let (key, selected) = (key.clone(), key.clone());
                    Label::new(cx, name)
                        .class("chip")
                        .class("button")
                        .class("lib-chip")
                        .toggle_class("on", UiData::lib_category.map(move |c| *c == selected))
                        .cursor(CursorIcon::Hand)
                        .on_press(move |cx| cx.emit(UiEvent::LibCategory(key.clone())));
                }
            })
            .height(Auto)
            .col_between(Pixels(6.0));
        }
    })
    .height(Auto)
    .row_between(Pixels(6.0));
}

fn item_list(
    cx: &mut Context,
    items: Arc<Vec<Item>>,
    settings: &Settings,
    shown: Vec<usize>,
    source: LibSource,
) {
    let favourites = settings.favourites.clone();
    ScrollView::new(cx, 0.0, 0.0, false, true, move |cx| {
        VStack::new(cx, |cx| {
            if shown.is_empty() {
                let hint = match source {
                    LibSource::Factory => "Nothing matches the search.",
                    LibSource::Mine => {
                        "No samples yet: put WAV, FLAC or MP3 files in your Samples folder \
                         (below), or add a folder."
                    }
                    LibSource::Favourites => "Mark samples with ☆ to find them here.",
                };
                Label::new(cx, hint).class("soon-text");
            }
            for &i in &shown {
                let item = &items[i];
                let favourite = favourites.contains(&item.key());
                HStack::new(cx, |cx| {
                    Label::new(
                        cx,
                        UiData::previewing.map(move |p| if *p == Some(i) { "■" } else { "▶" }),
                    )
                    .class("mini-button")
                    .class("play")
                    .toggle_class("on", UiData::previewing.map(move |p| *p == Some(i)))
                    .cursor(CursorIcon::Hand)
                    .on_press(move |cx| cx.emit(UiEvent::LibPreview(i)))
                    .tooltip(|cx| {
                        Label::new(cx, "Preview");
                    });
                    VStack::new(cx, |cx| {
                        Label::new(cx, &item.name).class("lib-name");
                        Label::new(cx, &item.category.to_uppercase()).class("meta");
                    })
                    .height(Auto)
                    .row_between(Pixels(0.0));
                    Label::new(cx, if favourite { "★" } else { "☆" })
                        .class("mini-button")
                        .toggle_class("fav", favourite)
                        .cursor(CursorIcon::Hand)
                        .on_press(move |cx| cx.emit(UiEvent::LibFavourite(i)))
                        .tooltip(|cx| {
                            Label::new(cx, "Favourite");
                        });
                    Label::new(cx, "+")
                        .class("mini-button")
                        .cursor(CursorIcon::Hand)
                        .on_press(move |cx| cx.emit(UiEvent::LibLoad(i)))
                        .tooltip(|cx| {
                            Label::new(cx, "Load into the next free slot");
                        });
                })
                .class("lib-item")
                .toggle_class("dragging", UiData::lib_drag.map(move |d| *d == Some(i)))
                .cursor(CursorIcon::Hand)
                .on_mouse_down(move |cx, button| {
                    if button == MouseButton::Left {
                        cx.emit(UiEvent::LibDragStart(i));
                    }
                });
            }
        })
        .height(Auto)
        .row_between(Pixels(2.0))
        .child_right(Pixels(10.0));
    })
    .height(Stretch(1.0));
}

fn footer(cx: &mut Context) {
    let folder = library::samples_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    VStack::new(cx, move |cx| {
        Label::new(cx, &folder).class("meta").class("folder");
        HStack::new(cx, |cx| {
            Label::new(cx, "Add folder…")
                .class("small-button")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::LibAddFolder));
            Label::new(cx, "Rescan")
                .class("small-button")
                .cursor(CursorIcon::Hand)
                .on_press(|cx| cx.emit(UiEvent::LibRescan));
        })
        .height(Auto)
        .col_between(Pixels(8.0));
    })
    .height(Auto)
    .row_between(Pixels(6.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::factory_items;

    #[test]
    fn filters_by_source_category_and_search() {
        let items = factory_items();
        let mut settings = Settings::default();
        let all = visible(&items, &settings, LibSource::Factory, None, "");
        assert_eq!(all.len(), items.len());
        assert!(visible(&items, &settings, LibSource::Mine, None, "").is_empty());

        let subs = visible(&items, &settings, LibSource::Factory, None, "sub 4");
        let names: Vec<&str> = subs.iter().map(|&i| items[i].name.as_str()).collect();
        assert_eq!(names, ["Sub 40", "Sub 45"]);

        let rumbles = visible(&items, &settings, LibSource::Factory, Some("Rumbles"), "");
        assert!(!rumbles.is_empty());
        assert!(rumbles.iter().all(|&i| items[i].category == "Rumbles"));
        // Search also matches the category.
        assert_eq!(
            visible(&items, &settings, LibSource::Factory, None, "rumbles hall").len(),
            2
        );

        settings.favourites.insert(items[5].key());
        assert_eq!(
            visible(&items, &settings, LibSource::Favourites, None, ""),
            vec![5]
        );
        let cats = categories(&items, &settings, LibSource::Factory);
        assert_eq!(cats[0], "Kicks");
        assert_eq!(cats.len(), 5);
    }
}
