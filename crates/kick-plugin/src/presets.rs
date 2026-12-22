//! Presets: factory kicks, user presets on disk, and Randomise.
//!
//! A preset is a nih-plug [`PluginState`]: every parameter's plain value plus the persisted
//! fields (the samples), without the editor's window size. The editor loads one with
//! `GuiContext::set_state`, which also serves A/B.
//!
//! Factory presets are written as edits to the default state, by parameter ID; a test checks
//! every ID and range. User presets are JSON files in [`user_dir`].

use nih_plug::prelude::*;
use nih_plug::wrapper::state::ParamValue;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::KickSurgeonParams;

/// The persisted field that holds the editor's size: not part of a preset.
const EDITOR_FIELD: &str = "editor-state";
/// File extension of user presets.
pub const EXTENSION: &str = "kspreset";
/// Extension of presets saved before the rename; still read.
const LEGACY_EXTENSION: &str = "kfpreset";
/// Category of presets saved by the user.
pub const USER: &str = "User";

#[derive(Debug, Clone)]
pub struct Preset {
    pub name: String,
    pub category: String,
    /// The file, for user presets.
    pub path: Option<PathBuf>,
    pub state: PluginState,
}

/// The JSON file of a user preset.
#[derive(Serialize, Deserialize)]
struct PresetFile {
    format: String,
    name: String,
    state: PluginState,
}

const FORMAT: &str = "kick-surgeon-preset-1";
/// The format of presets saved before the rename (same content).
const LEGACY_FORMAT: &str = "kickforge-preset-1";

// ---------------------------------------------------------------- state helpers

/// The state of a parameter object, as a preset (no editor size).
pub fn state_of(params: &KickSurgeonParams) -> PluginState {
    let values = params
        .param_map()
        .into_iter()
        .map(|(id, ptr, _)| {
            // SAFETY: the pointers come from `params`, which outlives this call.
            let value = unsafe {
                match ptr {
                    ParamPtr::FloatParam(_) => ParamValue::F32(ptr.unmodulated_plain_value()),
                    ParamPtr::BoolParam(_) => ParamValue::Bool(ptr.unmodulated_plain_value() > 0.5),
                    ParamPtr::IntParam(_) | ParamPtr::EnumParam(_) => {
                        ParamValue::I32(ptr.unmodulated_plain_value().round() as i32)
                    }
                }
            };
            (id, value)
        })
        .collect();
    PluginState {
        version: env!("CARGO_PKG_VERSION").to_string(),
        params: values,
        fields: without_editor(params.serialize_fields()),
    }
}

fn without_editor(mut fields: BTreeMap<String, String>) -> BTreeMap<String, String> {
    fields.remove(EDITOR_FIELD);
    fields
}

/// A state from the host or the editor, made into a preset (the window size is left out, so
/// loading it does not resize the editor).
pub fn as_preset(mut state: PluginState) -> PluginState {
    state.fields = without_editor(state.fields);
    state
}

/// The default kick: every parameter at its default, no samples.
pub fn default_state() -> PluginState {
    state_of(&KickSurgeonParams::default())
}

// ---------------------------------------------------------------- user presets

/// Where user presets live.
pub fn user_dir() -> Option<PathBuf> {
    let (data, legacy) = data_dirs()?;
    // Tests never move the real user folder (`legacy_data_folder_moves_once` uses a temp one).
    if !cfg!(test) {
        migrate_legacy(&legacy, &data);
    }
    let presets = if cfg!(any(target_os = "macos", target_os = "windows")) {
        "Presets"
    } else {
        "presets"
    };
    Some(data.join(presets))
}

/// The user data folder, and where it was before the rename (Kickforge).
fn data_dirs() -> Option<(PathBuf, PathBuf)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home?.join("Library/Application Support")
    } else if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".local/share")))?
    };
    let (new, old) = if cfg!(any(target_os = "macos", target_os = "windows")) {
        ("Kick Surgeon", "Kickforge")
    } else {
        ("kick-surgeon", "kickforge")
    };
    Some((base.join(new), base.join(old)))
}

/// Moves the user data from its pre-rename folder, once: only when the new folder does not
/// exist yet. Failing leaves both as they are (the old presets stay where they were).
fn migrate_legacy(legacy: &Path, data: &Path) {
    if legacy.is_dir() && !data.exists() {
        let _ = std::fs::rename(legacy, data);
    }
}

/// User presets in `dir`, sorted by name. Unreadable files are skipped.
pub fn load_dir(dir: &Path) -> Vec<Preset> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut presets: Vec<Preset> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == EXTENSION || e == LEGACY_EXTENSION)
        })
        .filter_map(|p| read(&p).ok())
        .collect();
    presets.sort_by_key(|p| p.name.to_lowercase());
    presets
}

pub fn read(path: &Path) -> Result<Preset, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let file: PresetFile = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if file.format != FORMAT && file.format != LEGACY_FORMAT {
        return Err(format!("not a Kick Surgeon preset ({})", file.format));
    }
    Ok(Preset {
        name: file.name,
        category: USER.to_string(),
        path: Some(path.to_path_buf()),
        state: as_preset(file.state),
    })
}

/// Writes a user preset into `dir` (created if needed), replacing one with the same name.
pub fn write(dir: &Path, name: &str, state: &PluginState) -> Result<Preset, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the preset a name".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.{EXTENSION}", file_stem(name)));
    let state = as_preset(state.clone());
    let file = PresetFile {
        format: FORMAT.to_string(),
        name: name.to_string(),
        state: state.clone(),
    };
    let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    // A pre-rename file of the same name is replaced by this one.
    let _ = std::fs::remove_file(path.with_extension(LEGACY_EXTENSION));
    Ok(Preset {
        name: name.to_string(),
        category: USER.to_string(),
        path: Some(path),
        state,
    })
}

/// A file name for a preset name: letters, digits, space, `-` and `_` only.
fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    stem.trim().chars().take(80).collect()
}

/// Factory presets, then the user's.
pub fn all() -> Vec<Preset> {
    let mut presets = factory();
    if let Some(dir) = user_dir() {
        presets.extend(load_dir(&dir));
    }
    presets
}

/// The categories in browsing order.
pub fn categories(presets: &[Preset]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in presets {
        if !out.contains(&p.category) {
            out.push(p.category.clone());
        }
    }
    out
}

// ---------------------------------------------------------------- factory presets

/// Edits a state by parameter ID, in each parameter's plain unit.
pub struct Edit {
    state: PluginState,
}

impl Edit {
    fn new() -> Self {
        Self {
            state: default_state(),
        }
    }

    fn set(&mut self, id: &str, v: ParamValue) -> &mut Self {
        debug_assert!(self.state.params.contains_key(id), "unknown parameter {id}");
        self.state.params.insert(id.to_string(), v);
        self
    }

    /// A plain float (Hz, ms, %, or dB for parameters shown in dB but stored as dB).
    fn f(&mut self, id: &str, v: f32) -> &mut Self {
        self.set(id, ParamValue::F32(v))
    }

    /// A level stored as linear gain, given in dB.
    fn gain_db(&mut self, id: &str, db: f32) -> &mut Self {
        self.f(id, util::db_to_gain(db))
    }

    fn on(&mut self, id: &str, on: bool) -> &mut Self {
        self.set(id, ParamValue::Bool(on))
    }

    /// An enum parameter, by variant index.
    fn pick(&mut self, id: &str, index: i32) -> &mut Self {
        self.set(id, ParamValue::I32(index))
    }

    // ---- layer shortcuts

    /// Body: start and end pitch (Hz), sweep (ms), curve (0..1), decay (ms), drive (0..1).
    fn body(
        &mut self,
        start: f32,
        end: f32,
        sweep: f32,
        curve: f32,
        decay: f32,
        drive: f32,
    ) -> &mut Self {
        self.f("body_start", start)
            .f("body_end", end)
            .f("body_sweep", sweep)
            .f("body_curve", curve)
            .f("body_decay", decay)
            .f("body_drive", drive)
    }

    fn triangle(&mut self) -> &mut Self {
        self.pick("body_wave", 1)
    }

    /// Click: noise (or blip), tone (Hz), decay (ms), level (dB), high-pass (Hz).
    fn click(&mut self, blip: bool, tone: f32, decay: f32, level_db: f32, hp: f32) -> &mut Self {
        self.on("click_on", true)
            .pick("click_source", blip as i32)
            .f("click_tone", tone)
            .f("click_decay", decay)
            .gain_db("click_level", level_db)
            .f("click_hp", hp)
    }

    fn no_click(&mut self) -> &mut Self {
        self.on("click_on", false)
    }

    /// Rumble: space (0 room, 1 hall, 2 plate), send, decay (s), drive, low-pass (Hz), duck,
    /// release (ms), level (dB).
    #[allow(clippy::too_many_arguments)]
    fn rumble(
        &mut self,
        space: i32,
        send: f32,
        decay: f32,
        drive: f32,
        lowpass: f32,
        duck: f32,
        release: f32,
        level_db: f32,
    ) -> &mut Self {
        self.on("rumble_on", true)
            .pick("rumble_space", space)
            .f("rumble_send", send)
            .f("rumble_decay", decay)
            .f("rumble_drive", drive)
            .f("rumble_lowpass", lowpass)
            .f("rumble_duck", duck)
            .f("rumble_release", release)
            .gain_db("rumble_level", level_db)
    }

    fn no_rumble(&mut self) -> &mut Self {
        self.on("rumble_on", false)
    }

    // ---- FX shortcuts

    fn drive(&mut self, amount: f32, tone: f32) -> &mut Self {
        self.on("fx_drive_on", true)
            .f("fx_drive", amount)
            .f("fx_drive_tone", tone)
    }

    fn eq(&mut self, low: f32, mid: f32, freq: f32, high: f32) -> &mut Self {
        self.on("fx_eq_on", true)
            .f("fx_eq_low", low)
            .f("fx_eq_mid", mid)
            .f("fx_eq_freq", freq)
            .f("fx_eq_high", high)
    }

    fn transient(&mut self, attack: f32, sustain: f32) -> &mut Self {
        self.on("fx_tr_on", true)
            .f("fx_tr_attack", attack)
            .f("fx_tr_sustain", sustain)
    }

    /// Low cut and high cut (Hz; 10 and 20 000 are off), 24 dB/oct.
    fn filter(&mut self, low: f32, high: f32) -> &mut Self {
        self.on("fx_filter_on", true)
            .f("fx_filter_low", low)
            .f("fx_filter_high", high)
    }

    fn glue(&mut self, threshold: f32, ratio: f32) -> &mut Self {
        self.on("fx_glue_on", true)
            .f("fx_glue_thresh", threshold)
            .f("fx_glue_ratio", ratio)
    }

    fn clip(&mut self, gain: f32, knee: f32) -> &mut Self {
        self.on("fx_clip_on", true)
            .f("fx_clip_gain", gain)
            .f("fx_clip_knee", knee)
    }

    fn limit(&mut self, gain: f32) -> &mut Self {
        self.on("fx_lim_on", true).f("fx_lim_gain", gain)
    }
}

type Recipe = fn(&mut Edit);

/// (category, name, recipe). Every recipe starts from the default kick.
const FACTORY: &[(&str, &str, Recipe)] = &[
    ("Init", "Default Kick", |_| {}),
    // ---- Peak time
    ("Peak Time", "Warehouse Standard", |p| {
        p.body(380.0, 48.0, 30.0, 0.5, 320.0, 0.35)
            .click(false, 4500.0, 8.0, -8.0, 1200.0)
            .rumble(1, 0.4, 1.6, 0.5, 170.0, 0.8, 120.0, -11.0)
            .clip(3.0, 0.4);
    }),
    ("Peak Time", "Big Room Punch", |p| {
        p.body(520.0, 50.0, 24.0, 0.45, 260.0, 0.4)
            .click(true, 3500.0, 6.0, -6.0, 800.0)
            .no_rumble()
            .transient(5.0, -2.0)
            .clip(4.0, 0.4);
    }),
    ("Peak Time", "Long Tail 128", |p| {
        p.body(300.0, 46.0, 40.0, 0.55, 700.0, 0.25)
            .click(false, 5000.0, 6.0, -10.0, 1500.0)
            .rumble(1, 0.3, 2.0, 0.4, 150.0, 0.85, 140.0, -13.0)
            .glue(-20.0, 3.0);
    }),
    ("Peak Time", "Driver", |p| {
        p.body(450.0, 52.0, 26.0, 0.5, 240.0, 0.55)
            .click(false, 6000.0, 10.0, -6.0, 1500.0)
            .no_rumble()
            .drive(0.4, 4000.0)
            .clip(5.0, 0.3);
    }),
    ("Peak Time", "Club Thump", |p| {
        p.body(260.0, 55.0, 35.0, 0.6, 280.0, 0.2)
            .click(true, 2200.0, 5.0, -12.0, 600.0)
            .no_rumble()
            .eq(3.0, -2.0, 400.0, 0.0)
            .limit(3.0);
    }),
    ("Peak Time", "Festival Low End", |p| {
        p.body(340.0, 44.0, 34.0, 0.55, 420.0, 0.3)
            .click(false, 4000.0, 7.0, -9.0, 1000.0)
            .rumble(1, 0.35, 1.4, 0.4, 130.0, 0.9, 110.0, -12.0)
            .eq(2.0, -3.0, 300.0, 1.0)
            .limit(4.0);
    }),
    // ---- Hard
    ("Hard", "Hard Hit", |p| {
        p.body(600.0, 55.0, 20.0, 0.4, 300.0, 0.7)
            .click(false, 7000.0, 12.0, -4.0, 2000.0)
            .no_rumble()
            .drive(0.6, 5000.0)
            .clip(8.0, 0.2);
    }),
    ("Hard", "Schranz Gun", |p| {
        p.body(800.0, 60.0, 15.0, 0.35, 200.0, 0.85)
            .click(false, 8000.0, 15.0, -3.0, 2500.0)
            .no_rumble()
            .drive(0.8, 6000.0)
            .filter(35.0, 20_000.0)
            .clip(10.0, 0.2);
    }),
    ("Hard", "Distorted Pressure", |p| {
        p.body(420.0, 50.0, 30.0, 0.5, 450.0, 0.9)
            .click(false, 5000.0, 10.0, -6.0, 1500.0)
            .rumble(2, 0.5, 1.2, 0.9, 260.0, 0.7, 100.0, -9.0)
            .drive(0.7, 3000.0)
            .glue(-24.0, 6.0)
            .clip(6.0, 0.3);
    }),
    ("Hard", "Hardgroove Knock", |p| {
        p.body(350.0, 62.0, 18.0, 0.4, 180.0, 0.5)
            .click(true, 3000.0, 4.0, -6.0, 900.0)
            .no_rumble()
            .transient(6.0, -4.0)
            .clip(4.0, 0.4);
    }),
    ("Hard", "Overdrive 150", |p| {
        p.body(700.0, 58.0, 22.0, 0.45, 350.0, 0.75)
            .click(false, 5500.0, 9.0, -5.0, 1500.0)
            .rumble(0, 0.3, 0.8, 0.8, 300.0, 0.9, 80.0, -14.0)
            .drive(0.9, 2400.0)
            .limit(6.0);
    }),
    ("Hard", "Pounder", |p| {
        p.body(500.0, 54.0, 25.0, 0.5, 380.0, 0.6)
            .click(false, 6500.0, 8.0, -5.0, 1800.0)
            .no_rumble()
            .transient(4.0, 2.0)
            .glue(-18.0, 4.0)
            .clip(7.0, 0.3);
    }),
    // ---- Industrial
    ("Industrial", "Steel Mill", |p| {
        p.triangle()
            .body(500.0, 50.0, 25.0, 0.5, 400.0, 0.6)
            .click(false, 9000.0, 20.0, -4.0, 3000.0)
            .rumble(2, 0.5, 1.2, 0.9, 300.0, 0.7, 100.0, -9.0)
            .eq(0.0, -4.0, 500.0, 3.0)
            .clip(6.0, 0.3);
    }),
    ("Industrial", "Concrete", |p| {
        p.body(320.0, 44.0, 45.0, 0.6, 550.0, 0.5)
            .click(false, 3500.0, 12.0, -8.0, 800.0)
            .rumble(0, 0.55, 1.0, 0.7, 140.0, 0.8, 120.0, -9.0)
            .drive(0.5, 3000.0)
            .glue(-22.0, 4.0);
    }),
    ("Industrial", "Noise Floor", |p| {
        p.body(400.0, 48.0, 28.0, 0.5, 300.0, 0.4)
            .click(false, 3000.0, 40.0, -6.0, 600.0)
            .f("click_width", 0.6)
            .rumble(1, 0.5, 2.5, 0.8, 200.0, 0.6, 150.0, -10.0)
            .filter(30.0, 9000.0)
            .clip(5.0, 0.4);
    }),
    ("Industrial", "Machine Room", |p| {
        p.triangle()
            .body(260.0, 47.0, 50.0, 0.6, 500.0, 0.45)
            .click(true, 2500.0, 8.0, -10.0, 700.0)
            .rumble(0, 0.6, 0.9, 0.7, 220.0, 0.8, 90.0, -9.0)
            .drive(0.3, 3500.0)
            .clip(4.0, 0.4);
    }),
    ("Industrial", "Rust", |p| {
        p.body(480.0, 53.0, 24.0, 0.5, 320.0, 0.65)
            .click(true, 1800.0, 15.0, -6.0, 500.0)
            .no_rumble()
            .drive(0.6, 1500.0)
            .eq(1.0, 0.0, 350.0, -3.0)
            .clip(6.0, 0.3);
    }),
    // ---- Rumble
    ("Rumble", "Classic Rumble", |p| {
        p.body(400.0, 45.0, 30.0, 0.5, 240.0, 0.3)
            .rumble(1, 0.45, 1.8, 0.6, 180.0, 0.8, 120.0, -9.0);
    }),
    ("Rumble", "Sub Rumble", |p| {
        p.body(300.0, 42.0, 35.0, 0.55, 260.0, 0.2)
            .click(false, 4000.0, 6.0, -12.0, 1200.0)
            .rumble(1, 0.5, 2.6, 0.4, 110.0, 0.9, 150.0, -8.0)
            .filter(10.0, 8000.0);
    }),
    ("Rumble", "Gritty Rumble", |p| {
        p.body(420.0, 47.0, 28.0, 0.5, 250.0, 0.4)
            .rumble(2, 0.5, 1.5, 0.9, 250.0, 0.7, 100.0, -8.0)
            .drive(0.3, 4000.0);
    }),
    ("Rumble", "Rolling Rumble", |p| {
        p.body(380.0, 46.0, 30.0, 0.5, 200.0, 0.3)
            .rumble(1, 0.4, 3.5, 0.6, 160.0, 0.6, 200.0, -10.0)
            .glue(-20.0, 3.0);
    }),
    ("Rumble", "Tight Rumble", |p| {
        p.body(450.0, 50.0, 24.0, 0.5, 220.0, 0.35)
            .rumble(0, 0.35, 0.9, 0.6, 200.0, 0.9, 80.0, -10.0)
            .glue(-18.0, 4.0);
    }),
    ("Rumble", "Dark Rumble", |p| {
        p.body(320.0, 43.0, 35.0, 0.55, 260.0, 0.3)
            .rumble(1, 0.55, 2.8, 0.7, 90.0, 0.8, 160.0, -8.0)
            .f("tokick_tilt", -2.0)
            .eq(1.0, 0.0, 350.0, -4.0);
    }),
    // ---- Minimal
    ("Minimal", "Minimal Dot", |p| {
        p.body(240.0, 52.0, 18.0, 0.4, 140.0, 0.1)
            .click(true, 2500.0, 3.0, -14.0, 800.0)
            .no_rumble();
    }),
    ("Minimal", "Micro Tick", |p| {
        p.body(300.0, 60.0, 12.0, 0.45, 110.0, 0.15)
            .click(false, 9000.0, 2.0, -8.0, 4000.0)
            .no_rumble();
    }),
    ("Minimal", "Soft Pulse", |p| {
        p.body(180.0, 48.0, 30.0, 0.6, 220.0, 0.05)
            .no_click()
            .no_rumble()
            .eq(2.0, 0.0, 350.0, 0.0);
    }),
    ("Minimal", "Long Sine", |p| {
        p.body(150.0, 44.0, 40.0, 0.6, 1200.0, 0.05)
            .click(true, 2000.0, 3.0, -16.0, 600.0)
            .no_rumble()
            .limit(2.0);
    }),
    ("Minimal", "Tight Box", |p| {
        p.triangle()
            .body(280.0, 58.0, 16.0, 0.4, 160.0, 0.2)
            .click(false, 6000.0, 4.0, -10.0, 2000.0)
            .no_rumble()
            .transient(4.0, -6.0);
    }),
    // ---- Deep / Dub
    ("Deep / Dub", "Dub Chamber", |p| {
        p.body(260.0, 46.0, 35.0, 0.55, 380.0, 0.15)
            .click(true, 2200.0, 5.0, -14.0, 600.0)
            .rumble(2, 0.5, 3.0, 0.3, 300.0, 0.5, 300.0, -10.0)
            .eq(0.0, 0.0, 350.0, -3.0);
    }),
    ("Deep / Dub", "Deep Hall", |p| {
        p.body(220.0, 43.0, 45.0, 0.6, 500.0, 0.1)
            .no_click()
            .rumble(1, 0.6, 4.5, 0.2, 140.0, 0.6, 250.0, -9.0);
    }),
    ("Deep / Dub", "Fog", |p| {
        p.body(260.0, 45.0, 40.0, 0.6, 450.0, 0.2)
            .click(false, 2500.0, 15.0, -14.0, 500.0)
            .rumble(1, 0.6, 3.5, 0.4, 120.0, 0.4, 300.0, -9.0)
            .filter(10.0, 6000.0);
    }),
    ("Deep / Dub", "Submerged", |p| {
        p.body(200.0, 41.0, 50.0, 0.65, 600.0, 0.15)
            .no_click()
            .rumble(0, 0.4, 2.0, 0.3, 100.0, 0.7, 200.0, -11.0)
            .filter(25.0, 5000.0);
    }),
    ("Deep / Dub", "Basement", |p| {
        p.body(340.0, 47.0, 30.0, 0.5, 350.0, 0.3)
            .click(false, 3500.0, 6.0, -12.0, 1000.0)
            .rumble(0, 0.45, 1.4, 0.5, 160.0, 0.8, 140.0, -10.0)
            .glue(-16.0, 3.0);
    }),
];

pub fn factory() -> Vec<Preset> {
    FACTORY
        .iter()
        .map(|(category, name, recipe)| {
            let mut edit = Edit::new();
            recipe(&mut edit);
            Preset {
                name: name.to_string(),
                category: category.to_string(),
                path: None,
                state: edit.state,
            }
        })
        .collect()
}

// ---------------------------------------------------------------- randomise

/// Ranges for Randomise, in each parameter's plain unit. `log` picks evenly in pitch/time
/// rather than in Hz/ms.
struct Range {
    id: &'static str,
    min: f32,
    max: f32,
    log: bool,
}

const fn lin(id: &'static str, min: f32, max: f32) -> Range {
    Range {
        id,
        min,
        max,
        log: false,
    }
}

const fn log(id: &'static str, min: f32, max: f32) -> Range {
    Range {
        id,
        min,
        max,
        log: true,
    }
}

/// Synth layers: kept musical (a techno kick, not anything the knobs allow).
const SYNTH_RANGES: &[Range] = &[
    log("body_start", 180.0, 800.0),
    log("body_end", 40.0, 62.0),
    log("body_sweep", 12.0, 50.0),
    lin("body_curve", 0.3, 0.7),
    log("body_decay", 140.0, 700.0),
    lin("body_drive", 0.0, 0.8),
    log("click_tone", 1500.0, 9000.0),
    log("click_decay", 2.0, 25.0),
    lin("click_offset", -1.0, 2.0),
    log("click_hp", 300.0, 3000.0),
    lin("click_width", 0.0, 0.5),
    lin("rumble_send", 0.25, 0.6),
    log("rumble_decay", 0.8, 3.5),
    lin("rumble_drive", 0.2, 0.9),
    log("rumble_lowpass", 90.0, 280.0),
    lin("rumble_duck", 0.5, 0.95),
    log("rumble_release", 60.0, 300.0),
];

/// Levels (dB, stored as gain): (id, min dB, max dB).
const SYNTH_LEVELS: &[(&str, f32, f32)] =
    &[("click_level", -18.0, -3.0), ("rumble_level", -16.0, -7.0)];

/// FX knobs worth moving; the switches are picked separately.
const FX_RANGES: &[Range] = &[
    lin("fx_drive", 0.1, 0.7),
    log("fx_drive_tone", 1500.0, 8000.0),
    lin("fx_eq_low", -2.0, 4.0),
    lin("fx_eq_mid", -5.0, 1.0),
    log("fx_eq_freq", 200.0, 800.0),
    lin("fx_eq_high", -4.0, 3.0),
    lin("fx_tr_attack", 0.0, 8.0),
    lin("fx_tr_sustain", -6.0, 2.0),
    lin("fx_glue_thresh", -26.0, -12.0),
    log("fx_glue_ratio", 2.0, 6.0),
    lin("fx_clip_gain", 1.0, 8.0),
    lin("fx_clip_knee", 0.1, 0.6),
];

/// FX switches and the chance each is on.
const FX_SWITCHES: &[(&str, f32)] = &[
    ("fx_drive_on", 0.4),
    ("fx_eq_on", 0.3),
    ("fx_tr_on", 0.35),
    ("fx_glue_on", 0.4),
    ("fx_clip_on", 0.6),
];

/// A Randomise style: the generic ranges above, with these overrides. Overrides name the
/// same IDs as the generic tables (a test checks this), so a style only says what makes it
/// different.
pub struct Style {
    pub name: &'static str,
    /// What the style aims for (tooltip).
    pub about: &'static str,
    synth: &'static [Range],
    levels: &'static [(&'static str, f32, f32)],
    fx: &'static [Range],
    fx_switches: &'static [(&'static str, f32)],
    /// Chances: Click on, Rumble on, a triangle Body.
    click_on: f32,
    rumble_on: f32,
    triangle: f32,
    /// Rumble spaces to pick from (Room 0, Hall 1, Plate 2).
    spaces: &'static [i32],
}

/// Randomise styles, "Any" first (the generic ranges as they are).
pub const STYLES: &[Style] = &[
    Style {
        name: "Any",
        about: "Every musical range: anything from minimal to industrial",
        synth: &[],
        levels: &[],
        fx: &[],
        fx_switches: &[],
        click_on: 0.85,
        rumble_on: 0.6,
        triangle: 0.15,
        spaces: &[0, 1, 2],
    },
    Style {
        name: "Peak Time",
        about: "Big-room techno: punchy, mid-length body, a clear click, some glue",
        synth: &[
            log("body_start", 250.0, 600.0),
            log("body_end", 45.0, 56.0),
            log("body_sweep", 15.0, 35.0),
            log("body_decay", 250.0, 450.0),
            lin("body_drive", 0.1, 0.5),
            log("click_tone", 2500.0, 7000.0),
        ],
        levels: &[("click_level", -12.0, -4.0), ("rumble_level", -15.0, -9.0)],
        fx: &[lin("fx_clip_gain", 2.0, 5.0), lin("fx_tr_attack", 1.0, 5.0)],
        fx_switches: &[("fx_clip_on", 0.8), ("fx_glue_on", 0.5), ("fx_tr_on", 0.4)],
        click_on: 0.95,
        rumble_on: 0.5,
        triangle: 0.1,
        spaces: &[0, 1],
    },
    Style {
        name: "Hard",
        about: "Hard techno: high start, fast sweep, driven body, loud click, heavy clipping",
        synth: &[
            log("body_start", 400.0, 800.0),
            log("body_end", 48.0, 62.0),
            log("body_sweep", 12.0, 28.0),
            log("body_decay", 180.0, 380.0),
            lin("body_drive", 0.5, 0.8),
            log("click_tone", 3000.0, 9000.0),
        ],
        levels: &[("click_level", -8.0, -3.0), ("rumble_level", -14.0, -8.0)],
        fx: &[
            lin("fx_drive", 0.4, 0.7),
            lin("fx_clip_gain", 5.0, 8.0),
            lin("fx_tr_attack", 3.0, 8.0),
        ],
        fx_switches: &[
            ("fx_drive_on", 0.8),
            ("fx_clip_on", 0.95),
            ("fx_tr_on", 0.6),
        ],
        click_on: 1.0,
        rumble_on: 0.35,
        triangle: 0.25,
        spaces: &[0, 2],
    },
    Style {
        name: "Industrial",
        about: "Distorted and dark: driven body and rumble, long tails, dull top",
        synth: &[
            log("body_end", 40.0, 52.0),
            log("body_decay", 300.0, 700.0),
            lin("body_drive", 0.4, 0.8),
            lin("rumble_drive", 0.6, 0.9),
            log("rumble_decay", 1.5, 3.5),
        ],
        levels: &[("rumble_level", -12.0, -7.0)],
        fx: &[
            lin("fx_drive", 0.5, 0.7),
            lin("fx_eq_high", -4.0, 0.0),
            log("fx_drive_tone", 1500.0, 4000.0),
        ],
        fx_switches: &[("fx_drive_on", 0.9), ("fx_eq_on", 0.5), ("fx_clip_on", 0.8)],
        click_on: 0.7,
        rumble_on: 0.95,
        triangle: 0.35,
        spaces: &[0, 2],
    },
    Style {
        name: "Rumble",
        about: "The rumble leads: a short body into a long, ducked, low-passed tail",
        synth: &[
            log("body_decay", 140.0, 300.0),
            lin("rumble_send", 0.4, 0.6),
            log("rumble_decay", 2.0, 3.5),
            log("rumble_lowpass", 90.0, 200.0),
            lin("rumble_duck", 0.7, 0.95),
        ],
        levels: &[("click_level", -18.0, -8.0), ("rumble_level", -10.0, -7.0)],
        fx: &[lin("fx_glue_thresh", -24.0, -14.0)],
        fx_switches: &[("fx_glue_on", 0.6)],
        click_on: 0.7,
        rumble_on: 1.0,
        triangle: 0.1,
        spaces: &[1, 2],
    },
    Style {
        name: "Minimal",
        about: "Short and clean: tight body, little drive, a crisp click, no rumble mostly",
        synth: &[
            log("body_start", 200.0, 500.0),
            log("body_end", 48.0, 60.0),
            log("body_decay", 140.0, 260.0),
            lin("body_drive", 0.0, 0.2),
            log("click_tone", 3000.0, 9000.0),
            log("click_decay", 2.0, 10.0),
        ],
        levels: &[("click_level", -16.0, -6.0)],
        fx: &[lin("fx_clip_gain", 1.0, 3.0)],
        fx_switches: &[
            ("fx_drive_on", 0.1),
            ("fx_clip_on", 0.4),
            ("fx_glue_on", 0.3),
        ],
        click_on: 0.9,
        rumble_on: 0.15,
        triangle: 0.05,
        spaces: &[0],
    },
    Style {
        name: "Deep / Dub",
        about: "Low and round: slow sweep, long body, soft click, roomy rumble, darker top",
        synth: &[
            log("body_start", 180.0, 350.0),
            log("body_end", 40.0, 48.0),
            log("body_sweep", 25.0, 50.0),
            lin("body_curve", 0.5, 0.7),
            log("body_decay", 400.0, 700.0),
            lin("body_drive", 0.0, 0.3),
            log("click_tone", 1500.0, 4000.0),
            log("rumble_lowpass", 90.0, 160.0),
        ],
        levels: &[("click_level", -18.0, -10.0)],
        fx: &[lin("fx_eq_high", -4.0, -1.0)],
        fx_switches: &[("fx_eq_on", 0.6), ("fx_drive_on", 0.2), ("fx_clip_on", 0.4)],
        click_on: 0.75,
        rumble_on: 0.7,
        triangle: 0.05,
        spaces: &[1, 2],
    },
];

/// The style's range for a parameter, or the generic one.
fn styled<'a>(generic: &'a Range, overrides: &'a [Range]) -> &'a Range {
    overrides
        .iter()
        .find(|o| o.id == generic.id)
        .unwrap_or(generic)
}

fn pick(rng: &mut fastrand::Rng, r: &Range) -> f32 {
    let u = rng.f32();
    if r.log {
        r.min * (r.max / r.min).powf(u)
    } else {
        r.min + (r.max - r.min) * u
    }
}

fn flag(state: &PluginState, id: &str) -> bool {
    matches!(state.params.get(id), Some(ParamValue::Bool(true)))
}

/// Puts new samples into `state` (slot index, sample), each slot's length following its
/// sample, as loading it would.
pub fn replace_samples(state: &mut PluginState, samples: &[(usize, kick_core::SampleRef)]) {
    let mut bank: crate::samples::SampleBank = state
        .fields
        .get("samples")
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    for (slot, sample) in samples {
        let Some(entry) = bank.slots.get_mut(*slot) else {
            continue;
        };
        *entry = Some(sample.clone());
        let id = format!("slot_len_{}", slot + 1);
        if state.params.contains_key(&id) {
            let ms = (sample.seconds() * 1000.0).min(3000.0);
            state.params.insert(id, ParamValue::F32(ms));
        }
    }
    if let Ok(json) = serde_json::to_string(&bank) {
        state.fields.insert("samples".into(), json);
    }
}

/// A new kick from `state`: the synth layers (unless the Synth row is locked), the FX chain,
/// and the settings of every loaded, unlocked sample slot. Samples themselves, mutes, solos
/// and the chain order stay.
pub fn randomise(state: &mut PluginState, style: &Style, rng: &mut fastrand::Rng) {
    let set = |state: &mut PluginState, id: &str, v: ParamValue| {
        if state.params.contains_key(id) {
            state.params.insert(id.to_string(), v);
        }
    };

    if !flag(state, "synth_lock") {
        for r in SYNTH_RANGES {
            set(
                state,
                r.id,
                ParamValue::F32(pick(rng, styled(r, style.synth))),
            );
        }
        for &(id, lo, hi) in SYNTH_LEVELS {
            let (_, lo, hi) = style
                .levels
                .iter()
                .find(|l| l.0 == id)
                .copied()
                .unwrap_or((id, lo, hi));
            let db = lo + (hi - lo) * rng.f32();
            set(state, id, ParamValue::F32(util::db_to_gain(db)));
        }
        set(
            state,
            "body_wave",
            ParamValue::I32((rng.f32() < style.triangle) as i32),
        );
        set(state, "click_source", ParamValue::I32(rng.bool() as i32));
        let space = style.spaces[rng.usize(..style.spaces.len())];
        set(state, "rumble_space", ParamValue::I32(space));
        set(
            state,
            "click_on",
            ParamValue::Bool(rng.f32() < style.click_on),
        );
        set(
            state,
            "rumble_on",
            ParamValue::Bool(rng.f32() < style.rumble_on),
        );
    }

    for r in FX_RANGES {
        set(state, r.id, ParamValue::F32(pick(rng, styled(r, style.fx))));
    }
    for &(id, chance) in FX_SWITCHES {
        let chance = style
            .fx_switches
            .iter()
            .find(|s| s.0 == id)
            .map_or(chance, |s| s.1);
        set(state, id, ParamValue::Bool(rng.f32() < chance));
    }

    for slot in 1..=kick_core::SLOTS {
        if flag(state, &format!("slot_lock_{slot}")) {
            continue;
        }
        let id = |name: &str| format!("slot_{name}_{slot}");
        set(state, &id("vol"), ParamValue::F32(-12.0 + 12.0 * rng.f32()));
        // Pitch is CHAOS's (off: a fresh kick plays its samples at their own pitch).
        set(state, &id("pitch"), ParamValue::F32(0.0));
        set(state, &id("start"), ParamValue::F32(rng.f32() * 12.0));
        set(state, &id("drive"), ParamValue::F32(rng.f32() * 0.5));
    }
}

/// CHAOS: extra rolls on top of Randomise, or on their own (CHAOS dice).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Chaos {
    /// Every unlocked sample slot rolls -3 to +3 semitones.
    pub pitch: bool,
    /// The FX chain plays its modules in a new order (a Limiter stays last), with new
    /// settings in each.
    pub fx: bool,
}

impl Chaos {
    pub fn any(self) -> bool {
        self.pitch || self.fx
    }

    /// "Pitch + FX", "Pitch", "FX" or "Off".
    pub fn label(self) -> &'static str {
        match (self.pitch, self.fx) {
            (true, true) => "Pitch + FX",
            (true, false) => "Pitch",
            (false, true) => "FX",
            (false, false) => "Off",
        }
    }
}

/// Number of places in the FX chain (`fx_order_1`..).
const FX_PLACES: usize = 7;
/// `FxSlot` indices as stored in a state.
const FX_EMPTY: i32 = 0;
const FX_LIMITER: i32 = 7;

/// Applies the CHAOS rolls that are on, and only those: the rest of `state` stays.
pub fn chaos(state: &mut PluginState, chaos: Chaos, rng: &mut fastrand::Rng) {
    if chaos.pitch {
        for slot in 1..=kick_core::SLOTS {
            let id = format!("slot_pitch_{slot}");
            if !flag(state, &format!("slot_lock_{slot}")) && state.params.contains_key(&id) {
                let st = rng.i32(-3..=3) as f32;
                state.params.insert(id, ParamValue::F32(st));
            }
        }
    }
    if chaos.fx {
        let ids: Vec<String> = (1..=FX_PLACES).map(|i| format!("fx_order_{i}")).collect();
        let modules: Vec<i32> = ids
            .iter()
            .filter_map(|id| match state.params.get(id) {
                Some(ParamValue::I32(m)) if *m != FX_EMPTY => Some(*m),
                _ => None,
            })
            .collect();
        // Shuffle the modules in the chain; a limiter keeps the end so the level stays safe.
        let limiter = modules.contains(&FX_LIMITER);
        let mut order: Vec<i32> = modules.into_iter().filter(|m| *m != FX_LIMITER).collect();
        rng.shuffle(&mut order);
        if limiter {
            order.push(FX_LIMITER);
        }
        for (i, id) in ids.iter().enumerate() {
            if state.params.contains_key(id) {
                let m = order.get(i).copied().unwrap_or(FX_EMPTY);
                state.params.insert(id.clone(), ParamValue::I32(m));
            }
        }
        for r in FX_RANGES {
            if state.params.contains_key(r.id) {
                state
                    .params
                    .insert(r.id.to_string(), ParamValue::F32(pick(rng, r)));
            }
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn legacy_data_folder_moves_once() {
        let root = std::env::temp_dir().join(format!("ks-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("Kickforge"), root.join("Kick Surgeon"));
        std::fs::create_dir_all(old.join("Presets")).unwrap();
        std::fs::write(old.join("Presets/a.txt"), "x").unwrap();
        migrate_legacy(&old, &new);
        assert!(new.join("Presets/a.txt").is_file() && !old.exists());
        // An existing new folder is never replaced.
        std::fs::create_dir_all(&old).unwrap();
        migrate_legacy(&old, &new);
        assert!(old.exists() && new.join("Presets/a.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn presets_saved_before_the_rename_still_load() {
        let dir = std::env::temp_dir().join(format!("ks-legacy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.kfpreset");
        let file = PresetFile {
            format: LEGACY_FORMAT.into(),
            name: "Old".into(),
            state: default_state(),
        };
        std::fs::write(&path, serde_json::to_string(&file).unwrap()).unwrap();
        assert_eq!(read(&path).unwrap().name, "Old");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn replaced_samples_land_in_the_state_with_their_length() {
        let mut state = default_state();
        let sample: kick_core::SampleRef =
            kick_core::Sample::new("new.wav", 48_000.0, vec![0.5; 24_000], vec![0.5; 24_000])
                .into();
        replace_samples(&mut state, &[(2, sample.clone())]);
        let bank: crate::samples::SampleBank =
            serde_json::from_str(&state.fields["samples"]).unwrap();
        assert_eq!(bank.used(), 1);
        assert_eq!(bank.slots[2].as_ref().unwrap().name, "new.wav");
        assert!(matches!(
            state.params["slot_len_3"],
            ParamValue::F32(ms) if (ms - 500.0).abs() < 0.01
        ));
    }

    use super::*;

    /// Every value in `state` names a real parameter, in its range and of its type.
    fn assert_valid(state: &PluginState, label: &str) {
        let params = KickSurgeonParams::default();
        let map: BTreeMap<String, ParamPtr> = params
            .param_map()
            .into_iter()
            .map(|(id, ptr, _)| (id, ptr))
            .collect();
        assert_eq!(state.params.len(), map.len(), "{label}");
        for (id, value) in &state.params {
            let ptr = map.get(id).unwrap_or_else(|| panic!("{label}: {id}"));
            // SAFETY: `params` outlives the pointers.
            unsafe {
                match (ptr, value) {
                    (ParamPtr::FloatParam(_), ParamValue::F32(v)) => {
                        let n = ptr.preview_normalized(*v);
                        let back = ptr.preview_plain(n);
                        assert!(
                            (back - v).abs() <= 1e-3 * v.abs().max(1.0),
                            "{label} {id}: {v} out of range ({back})"
                        );
                    }
                    (ParamPtr::BoolParam(_), ParamValue::Bool(_)) => {}
                    (ParamPtr::EnumParam(_), ParamValue::I32(i)) => {
                        let steps = ptr.step_count().unwrap_or(0) as i32;
                        assert!((0..=steps).contains(i), "{label} {id}: {i}");
                    }
                    _ => panic!("{label} {id}: wrong type {value:?}"),
                }
            }
        }
    }

    #[test]
    fn every_style_randomises_into_valid_states() {
        let ids: Vec<&str> = SYNTH_RANGES
            .iter()
            .chain(FX_RANGES)
            .map(|r| r.id)
            .chain(SYNTH_LEVELS.iter().map(|l| l.0))
            .chain(FX_SWITCHES.iter().map(|s| s.0))
            .collect();
        let mut rng = fastrand::Rng::with_seed(21);
        for style in STYLES {
            // Overrides only name parameters Randomise moves anyway.
            for id in style
                .synth
                .iter()
                .chain(style.fx)
                .map(|r| r.id)
                .chain(style.levels.iter().map(|l| l.0))
                .chain(style.fx_switches.iter().map(|s| s.0))
            {
                assert!(ids.contains(&id), "{}: {id} is not randomised", style.name);
            }
            assert!(!style.spaces.is_empty() && style.spaces.iter().all(|s| (0..3).contains(s)));
            for _ in 0..20 {
                let mut state = default_state();
                randomise(&mut state, style, &mut rng);
                assert_valid(&state, style.name);
            }
        }
    }

    fn order(state: &PluginState) -> Vec<i32> {
        (1..=FX_PLACES)
            .map(|i| match state.params[&format!("fx_order_{i}")] {
                ParamValue::I32(m) => m,
                ref v => panic!("{v:?}"),
            })
            .collect()
    }

    #[test]
    fn chaos_rolls_only_what_is_on() {
        let mut rng = fastrand::Rng::with_seed(9);
        let before = default_state();
        let mut state = before.clone();
        chaos(&mut state, Chaos::default(), &mut rng);
        assert_eq!(format!("{state:?}"), format!("{before:?}"));

        // Pitch: whole semitones in -3..=3, locked slots kept, nothing else moves.
        let mut state = before.clone();
        state
            .params
            .insert("slot_lock_2".into(), ParamValue::Bool(true));
        let reference = state.clone();
        let mut moved = false;
        for _ in 0..10 {
            chaos(
                &mut state,
                Chaos {
                    pitch: true,
                    fx: false,
                },
                &mut rng,
            );
            for slot in 1..=kick_core::SLOTS {
                let ParamValue::F32(st) = state.params[&format!("slot_pitch_{slot}")] else {
                    panic!()
                };
                assert!(st.fract() == 0.0 && (-3.0..=3.0).contains(&st));
                moved |= st != 0.0;
                if slot == 2 {
                    assert_eq!(st, 0.0);
                }
            }
        }
        assert!(moved);
        for (id, v) in &state.params {
            if !id.starts_with("slot_pitch_") {
                assert_eq!(
                    format!("{v:?}"),
                    format!("{:?}", reference.params[id]),
                    "{id}"
                );
            }
        }
        assert_valid(&state, "chaos pitch");

        // FX: the same modules in a new order, the limiter last, empties at the end.
        let mut state = before.clone();
        let mut chain = order(&state);
        chain.sort();
        let mut orders = std::collections::HashSet::new();
        for _ in 0..20 {
            chaos(
                &mut state,
                Chaos {
                    pitch: false,
                    fx: true,
                },
                &mut rng,
            );
            let o = order(&state);
            let mut sorted = o.clone();
            sorted.sort();
            assert_eq!(sorted, chain);
            let used: Vec<_> = o.iter().filter(|m| **m != FX_EMPTY).collect();
            if chain.contains(&FX_LIMITER) {
                assert_eq!(**used.last().unwrap(), FX_LIMITER);
            }
            orders.insert(o);
            assert_valid(&state, "chaos fx");
        }
        assert!(orders.len() > 3, "{orders:?}");
    }

    #[test]
    fn randomise_leaves_pitch_to_chaos() {
        let mut state = default_state();
        state
            .params
            .insert("slot_pitch_4".into(), ParamValue::F32(2.0));
        randomise(&mut state, &STYLES[0], &mut fastrand::Rng::with_seed(3));
        assert!(matches!(state.params["slot_pitch_4"], ParamValue::F32(v) if v == 0.0));
    }

    #[test]
    fn a_style_keeps_to_its_ranges() {
        let hard = STYLES.iter().find(|s| s.name == "Hard").unwrap();
        let deep = STYLES.iter().find(|s| s.name == "Deep / Dub").unwrap();
        let mut rng = fastrand::Rng::with_seed(4);
        for _ in 0..50 {
            let mut a = default_state();
            randomise(&mut a, hard, &mut rng);
            let mut b = default_state();
            randomise(&mut b, deep, &mut rng);
            let f = |s: &PluginState, id: &str| match s.params[id] {
                ParamValue::F32(v) => v,
                _ => panic!("{id}"),
            };
            assert!(f(&a, "body_drive") >= 0.5 && f(&b, "body_drive") <= 0.3);
            assert!(f(&a, "body_end") >= 48.0 && f(&b, "body_end") <= 48.0 + 1e-3);
        }
    }

    /// Every factory edit names a real parameter, with a value in its range and type.
    #[test]
    fn factory_presets_are_valid() {
        let presets = factory();
        assert!(presets.len() >= 30, "{} factory presets", presets.len());
        for p in &presets {
            assert_valid(&p.state, &p.name);
            // A preset clears the slots and keeps the window size out.
            assert!(p.state.fields.contains_key("samples"), "{}", p.name);
            assert!(!p.state.fields.contains_key(EDITOR_FIELD), "{}", p.name);
        }
        let mut names: Vec<_> = presets.iter().map(|p| &p.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), presets.len(), "duplicate names");
    }

    #[test]
    fn randomise_respects_locks_and_ranges() {
        let mut state = default_state();
        state
            .params
            .insert("slot_lock_3".into(), ParamValue::Bool(true));
        state
            .params
            .insert("slot_vol_3".into(), ParamValue::F32(4.5));
        let before = state.clone();
        let mut rng = fastrand::Rng::with_seed(7);
        randomise(&mut state, &STYLES[0], &mut rng);
        assert!(matches!(state.params["slot_vol_3"], ParamValue::F32(v) if v == 4.5));
        assert_ne!(
            format!("{:?}", state.params["body_start"]),
            format!("{:?}", before.params["body_start"])
        );
        assert_eq!(state.fields, before.fields);
        assert_eq!(state.params.len(), before.params.len());

        // Locking the synth keeps every synth parameter.
        let mut locked = before.clone();
        locked
            .params
            .insert("synth_lock".into(), ParamValue::Bool(true));
        let reference = locked.clone();
        randomise(&mut locked, &STYLES[0], &mut rng);
        for r in SYNTH_RANGES {
            assert_eq!(
                format!("{:?}", locked.params[r.id]),
                format!("{:?}", reference.params[r.id]),
                "{}",
                r.id
            );
        }
        // Every randomised ID exists.
        for id in SYNTH_RANGES.iter().chain(FX_RANGES).map(|r| r.id) {
            assert!(before.params.contains_key(id), "{id}");
        }
        for (id, ..) in SYNTH_LEVELS.iter().chain([]) {
            assert!(before.params.contains_key(*id), "{id}");
        }
        for (id, _) in FX_SWITCHES {
            assert!(before.params.contains_key(*id), "{id}");
        }
        for id in [
            "slot_vol_1",
            "slot_pitch_12",
            "slot_start_5",
            "slot_drive_2",
        ] {
            assert!(before.params.contains_key(id), "{id}");
        }
    }

    #[test]
    fn user_presets_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("kick-surgeon-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut state = factory()[3].state.clone();
        state.fields.insert(EDITOR_FIELD.into(), "{}".into());
        let saved = write(&dir, "My: Kick/1", &state).unwrap();
        assert_eq!(
            saved.path.as_ref().unwrap().file_name().unwrap(),
            "My_ Kick_1.kspreset"
        );
        let loaded = load_dir(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "My: Kick/1");
        assert_eq!(loaded[0].category, USER);
        assert!(!loaded[0].state.fields.contains_key(EDITOR_FIELD));
        assert_eq!(
            format!("{:?}", loaded[0].state.params),
            format!("{:?}", factory()[3].state.params)
        );
        assert!(write(&dir, "  ", &state).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
