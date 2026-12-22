//! The sample library: factory samples, the user's sample folders, and favourites.
//!
//! **Factory samples** are not files: each is a recipe for Kick Surgeon's own synth engine, rendered
//! on demand (a few ms). So they are original by construction, need no assets in the repo,
//! and sound the same everywhere. Their sample names start with `Factory/`.
//!
//! **My samples** are WAV/FLAC/MP3 files in the user's folders: the `Samples` folder next to
//! the presets, plus any folder added from the panel. A file's category is the subfolder it
//! sits in (or the folder's own name).
//!
//! Favourites and added folders are kept in `library.json` next to the presets.

use kick_core::{load_sample, render_kick, ClickSource, KickPatch, Sample, SampleRef, Space, Wave};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Prefix of factory sample names (as stored in a slot).
pub const FACTORY_PREFIX: &str = "Factory/";
/// Rate factory samples are rendered at (the slots resample them to the session).
const FACTORY_SR: f32 = 48_000.0;
/// Factory samples end where they fall below this level.
const TAIL_DB: f32 = -66.0;
const AUDIO_EXTENSIONS: &[&str] = &["wav", "wave", "flac", "mp3"];
/// How deep the user folders are searched.
const MAX_DEPTH: usize = 4;
/// At most this many files per folder scan (a whole drive picked by mistake stays usable).
const MAX_FILES: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Index into the factory recipes.
    Factory(usize),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub category: String,
    pub source: Source,
}

impl Item {
    /// Stable key for favourites.
    pub fn key(&self) -> String {
        match &self.source {
            Source::Factory(_) => format!("factory:{}/{}", self.category, self.name),
            Source::File(p) => format!("file:{}", p.display()),
        }
    }

    pub fn is_factory(&self) -> bool {
        matches!(self.source, Source::Factory(_))
    }

    /// The audio, ready for a slot. Factory samples are rendered here.
    pub fn load(&self) -> Result<SampleRef, String> {
        match &self.source {
            Source::Factory(i) => Ok(render_factory(*i).into()),
            Source::File(p) => load_sample(p).map(SampleRef::from),
        }
    }

    /// Does a slot's sample come from this item? (Its name, as stored in the slot.)
    pub fn matches_sample_name(&self, name: &str) -> bool {
        match &self.source {
            Source::Factory(_) => name == factory_sample_name(&self.category, &self.name),
            Source::File(p) => p.file_name().is_some_and(|f| f.to_string_lossy() == name),
        }
    }
}

fn factory_sample_name(category: &str, name: &str) -> String {
    format!("{FACTORY_PREFIX}{category}/{name}")
}

// ---------------------------------------------------------------- factory recipes

type Recipe = fn(&mut KickPatch);

/// Solo one synth layer (the others still feed it, e.g. the body into the rumble).
fn only_click(p: &mut KickPatch) {
    p.mix.click.solo = true;
}
fn only_body(p: &mut KickPatch) {
    p.mix.body.solo = true;
}
fn only_rumble(p: &mut KickPatch) {
    p.mix.rumble.solo = true;
}

fn body(p: &mut KickPatch, start: f32, end: f32, sweep_ms: f32, decay_ms: f32, drive: f32) {
    p.body.start_hz = start;
    p.body.end_hz = end;
    p.body.sweep_s = sweep_ms * 0.001;
    p.body.decay_s = decay_ms * 0.001;
    p.body.drive = drive;
}

fn click(p: &mut KickPatch, blip: bool, tone: f32, decay_ms: f32, hp: f32) {
    p.click.source = if blip {
        ClickSource::Blip
    } else {
        ClickSource::Noise
    };
    p.click.tone_hz = tone;
    p.click.decay_s = decay_ms * 0.001;
    p.click.hp_hz = hp;
    p.click.offset_s = 0.0;
}

fn rumble(p: &mut KickPatch, space: Space, send: f32, decay_s: f32, drive: f32, lowpass: f32) {
    p.rumble.space = space;
    p.rumble.send = send;
    p.rumble.decay_s = decay_s;
    p.rumble.drive = drive;
    p.rumble.lowpass_hz = lowpass;
}

const KICKS: &str = "Kicks";
const CLICKS: &str = "Clicks & Tops";
const BODIES: &str = "Bodies & Subs";
const RUMBLES: &str = "Rumbles";
const TEXTURES: &str = "Noise & Texture";

/// (category, name, recipe), each from the default patch with auto gain on.
const FACTORY: &[(&str, &str, Recipe)] = &[
    // ---- full kicks
    (KICKS, "Punch 01", |p| {
        body(p, 420.0, 50.0, 26.0, 260.0, 0.4)
    }),
    (KICKS, "Punch 02", |p| {
        body(p, 560.0, 54.0, 20.0, 220.0, 0.55);
        click(p, true, 3500.0, 6.0, 900.0);
    }),
    (KICKS, "Long 01", |p| {
        body(p, 320.0, 46.0, 38.0, 650.0, 0.25)
    }),
    (KICKS, "Long 02", |p| {
        body(p, 280.0, 43.0, 45.0, 900.0, 0.2);
        p.mix.rumble.on = false;
    }),
    (KICKS, "Hard 01", |p| {
        body(p, 700.0, 58.0, 18.0, 300.0, 0.85);
        click(p, false, 7000.0, 12.0, 2000.0);
    }),
    (KICKS, "Hard 02", |p| {
        body(p, 800.0, 60.0, 15.0, 240.0, 0.95);
        p.mix.rumble.on = false;
    }),
    (KICKS, "Soft 01", |p| {
        body(p, 200.0, 48.0, 30.0, 240.0, 0.05);
        p.mix.click.on = false;
        p.mix.rumble.on = false;
    }),
    (KICKS, "Tri 01", |p| {
        p.body.wave = Wave::Triangle;
        body(p, 380.0, 52.0, 24.0, 300.0, 0.3);
    }),
    (KICKS, "Short 01", |p| {
        body(p, 450.0, 62.0, 14.0, 120.0, 0.3);
        p.mix.rumble.on = false;
    }),
    (KICKS, "Rumbled 01", |p| {
        body(p, 400.0, 46.0, 28.0, 250.0, 0.35);
        rumble(p, Space::Hall, 0.5, 2.2, 0.7, 170.0);
    }),
    // ---- clicks and tops
    (CLICKS, "Noise Tick 01", |p| {
        only_click(p);
        click(p, false, 6000.0, 4.0, 2500.0);
    }),
    (CLICKS, "Noise Tick 02", |p| {
        only_click(p);
        click(p, false, 9000.0, 2.0, 4000.0);
    }),
    (CLICKS, "Noise Snap 01", |p| {
        only_click(p);
        click(p, false, 3500.0, 14.0, 900.0);
    }),
    (CLICKS, "Noise Snap 02", |p| {
        only_click(p);
        click(p, false, 2200.0, 25.0, 500.0);
    }),
    (CLICKS, "Blip 01", |p| {
        only_click(p);
        click(p, true, 2500.0, 5.0, 600.0);
    }),
    (CLICKS, "Blip 02", |p| {
        only_click(p);
        click(p, true, 4500.0, 3.0, 1500.0);
    }),
    (CLICKS, "Blip 03", |p| {
        only_click(p);
        click(p, true, 1500.0, 9.0, 300.0);
    }),
    (CLICKS, "Beater 01", |p| {
        body(p, 1800.0, 400.0, 4.0, 25.0, 0.4);
        p.mix.click.on = false;
        p.mix.rumble.on = false;
    }),
    (CLICKS, "Beater 02", |p| {
        body(p, 1400.0, 250.0, 6.0, 35.0, 0.6);
        click(p, false, 8000.0, 3.0, 3000.0);
        p.mix.rumble.on = false;
    }),
    (CLICKS, "Wide Top 01", |p| {
        only_click(p);
        click(p, false, 7000.0, 8.0, 2000.0);
        p.click.width = 0.9;
        p.to_kick.width = 1.5;
    }),
    // ---- bodies and subs
    (BODIES, "Sub 40", |p| {
        only_body(p);
        body(p, 160.0, 40.0, 40.0, 600.0, 0.05);
    }),
    (BODIES, "Sub 45", |p| {
        only_body(p);
        body(p, 180.0, 45.0, 35.0, 500.0, 0.05);
    }),
    (BODIES, "Sub 50", |p| {
        only_body(p);
        body(p, 200.0, 50.0, 30.0, 450.0, 0.05);
    }),
    (BODIES, "Sub 55", |p| {
        only_body(p);
        body(p, 220.0, 55.0, 28.0, 400.0, 0.05);
    }),
    (BODIES, "Body Warm 01", |p| {
        only_body(p);
        body(p, 300.0, 48.0, 30.0, 350.0, 0.35);
    }),
    (BODIES, "Body Driven 01", |p| {
        only_body(p);
        body(p, 450.0, 50.0, 24.0, 320.0, 0.8);
    }),
    (BODIES, "Body Tri 01", |p| {
        only_body(p);
        p.body.wave = Wave::Triangle;
        body(p, 350.0, 50.0, 26.0, 300.0, 0.2);
    }),
    (BODIES, "Body Short 01", |p| {
        only_body(p);
        body(p, 500.0, 60.0, 15.0, 140.0, 0.3);
    }),
    (BODIES, "Body Long 01", |p| {
        only_body(p);
        body(p, 260.0, 44.0, 40.0, 1100.0, 0.15);
    }),
    // ---- rumbles
    (RUMBLES, "Hall Rumble 01", |p| {
        only_rumble(p);
        rumble(p, Space::Hall, 0.5, 2.0, 0.6, 170.0);
    }),
    (RUMBLES, "Hall Rumble 02", |p| {
        only_rumble(p);
        rumble(p, Space::Hall, 0.6, 3.2, 0.4, 120.0);
    }),
    (RUMBLES, "Room Rumble 01", |p| {
        only_rumble(p);
        rumble(p, Space::Room, 0.5, 1.0, 0.7, 200.0);
    }),
    (RUMBLES, "Plate Rumble 01", |p| {
        only_rumble(p);
        rumble(p, Space::Plate, 0.5, 1.6, 0.9, 260.0);
    }),
    (RUMBLES, "Dark Rumble 01", |p| {
        only_rumble(p);
        rumble(p, Space::Hall, 0.6, 2.8, 0.7, 90.0);
    }),
    (RUMBLES, "Gritty Rumble 01", |p| {
        only_rumble(p);
        rumble(p, Space::Plate, 0.55, 1.4, 1.0, 300.0);
    }),
    // ---- noise and texture
    (TEXTURES, "Air Burst 01", |p| {
        only_click(p);
        click(p, false, 9000.0, 60.0, 3000.0);
        p.click.width = 1.0;
    }),
    (TEXTURES, "Dust 01", |p| {
        only_click(p);
        click(p, false, 1500.0, 80.0, 200.0);
        p.click.width = 0.6;
    }),
    (TEXTURES, "Thud Room 01", |p| {
        body(p, 250.0, 70.0, 20.0, 90.0, 0.5);
        rumble(p, Space::Room, 0.7, 0.8, 0.8, 400.0);
        p.mix.click.on = false;
    }),
    (TEXTURES, "Metal Hit 01", |p| {
        p.body.wave = Wave::Triangle;
        body(p, 2000.0, 700.0, 10.0, 60.0, 0.9);
        rumble(p, Space::Plate, 0.6, 1.2, 0.5, 1000.0);
        p.mix.click.on = false;
    }),
];

/// Renders factory sample `index`: mono-compatible, peak at −1 dBFS, cut after its tail.
pub fn render_factory(index: usize) -> Sample {
    let (category, name, recipe) = FACTORY[index.min(FACTORY.len() - 1)];
    let mut patch = KickPatch {
        auto_gain: true,
        ..Default::default()
    };
    recipe(&mut patch);
    let kick = render_kick(&patch, FACTORY_SR);
    let floor = kick_core::db_to_gain(TAIL_DB);
    let end = kick
        .left
        .iter()
        .zip(&kick.right)
        .rposition(|(l, r)| l.abs().max(r.abs()) > floor)
        .map_or(1, |i| i + 1);
    let (mut left, mut right) = (kick.left, kick.right);
    left.truncate(end);
    right.truncate(end);
    // Short fade to the cut, so it does not click.
    let fade = (0.005 * FACTORY_SR) as usize;
    for i in 0..fade.min(end) {
        let g = i as f32 / fade as f32;
        left[end - 1 - i] *= g;
        right[end - 1 - i] *= g;
    }
    Sample::new(factory_sample_name(category, name), FACTORY_SR, left, right)
}

pub fn factory_items() -> Vec<Item> {
    FACTORY
        .iter()
        .enumerate()
        .map(|(i, (category, name, _))| Item {
            name: name.to_string(),
            category: category.to_string(),
            source: Source::Factory(i),
        })
        .collect()
}

// ---------------------------------------------------------------- user folders

/// Kick Surgeon's folder for user data (the presets folder's parent).
pub fn data_dir() -> Option<PathBuf> {
    crate::presets::user_dir().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// The default "My samples" folder.
pub fn samples_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("Samples"))
}

/// Audio files under `root`, with their category: the first subfolder, or the root's name.
pub fn scan(root: &Path) -> Vec<Item> {
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Samples".into());
    let mut items = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if items.len() >= MAX_FILES {
                return items;
            }
            let hidden = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                if depth + 1 < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let audio = path.extension().is_some_and(|e| {
                AUDIO_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str())
            });
            if !audio {
                continue;
            }
            let category = path
                .strip_prefix(root)
                .ok()
                .and_then(|rel| {
                    let mut parts = rel.components();
                    let first = parts.next()?;
                    // Directly in the root: the root's name.
                    parts
                        .next()
                        .map(|_| first.as_os_str().to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| root_name.clone());
            let name = path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            items.push(Item {
                name,
                category,
                source: Source::File(path),
            });
        }
    }
    items.sort_by(|a, b| {
        (a.category.to_lowercase(), a.name.to_lowercase())
            .cmp(&(b.category.to_lowercase(), b.name.to_lowercase()))
    });
    items
}

// ---------------------------------------------------------------- settings

/// What the library remembers between sessions.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub favourites: BTreeSet<String>,
    /// Folders added besides the default `Samples` folder.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
}

impl Settings {
    fn path() -> Option<PathBuf> {
        data_dir().map(|d| d.join("library.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|p| Self::read(&p))
            .unwrap_or_default()
    }

    pub fn read(path: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("no user folder")?;
        self.write(&path)
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }

    /// The folders to scan: the default one first.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = samples_dir().into_iter().collect();
        for f in &self.folders {
            if !roots.contains(f) {
                roots.push(f.clone());
            }
        }
        roots
    }
}

/// Every library item: factory, then the user's folders.
pub fn all_items(settings: &Settings) -> Vec<Item> {
    let mut items = factory_items();
    for root in settings.roots() {
        items.extend(scan(&root));
    }
    items
}

/// Rolls stay away from the last this many picks (when the pool is big enough).
pub const NO_REPEAT_ROLLS: usize = 5;

/// Picks library samples without repeats. Each pool (a category of the factory or of the
/// user's folders) is a shuffled bag: a sample comes back only after every other one in its
/// pool has had a turn, and never within [`NO_REPEAT_ROLLS`] rolls, even across a new round.
#[derive(Debug, Default)]
pub struct Roller {
    bags: std::collections::HashMap<String, Vec<String>>,
    /// Keys of the latest picks, newest last.
    recent: std::collections::VecDeque<String>,
}

impl Roller {
    /// A sample from `pool` (named `pool_id`), never `current` when there is a choice.
    pub fn pick<'a>(
        &mut self,
        pool_id: &str,
        pool: &[&'a Item],
        current: Option<&str>,
        rng: &mut fastrand::Rng,
    ) -> Option<&'a Item> {
        if pool.is_empty() {
            return None;
        }
        let keys: Vec<String> = pool.iter().map(|i| i.key()).collect();
        // Avoid the current sample and the latest picks from this pool, leaving at least one.
        let mut avoid: Vec<&str> = current.into_iter().collect();
        for k in self.recent.iter().rev() {
            if avoid.len() >= NO_REPEAT_ROLLS.min(pool.len() - 1) {
                break;
            }
            if keys.contains(k) && !avoid.contains(&k.as_str()) {
                avoid.push(k);
            }
        }
        avoid.truncate(pool.len() - 1);

        let bag = self.bags.entry(pool_id.to_string()).or_default();
        // The pool may have changed since (a rescan): drop what is gone.
        bag.retain(|k| keys.contains(k));
        let mut chosen = None;
        for _ in 0..2 {
            if bag.is_empty() {
                *bag = keys.clone();
                rng.shuffle(bag);
            }
            if let Some(at) = bag.iter().position(|k| !avoid.contains(&k.as_str())) {
                chosen = Some(bag.remove(at));
                break;
            }
            // Only avoided samples left in this round: start the next one.
            bag.clear();
        }
        let key = chosen?;
        self.recent.push_back(key.clone());
        while self.recent.len() > 4 * NO_REPEAT_ROLLS {
            self.recent.pop_front();
        }
        pool.iter().copied().find(|i| i.key() == key)
    }
}

/// Another item from the same category (and source) as the sample named `current`, or from
/// the kicks if `current` is not in the library, picked by `roller` (no repeats).
pub fn dice<'a>(
    items: &'a [Item],
    current: Option<&str>,
    roller: &mut Roller,
    rng: &mut fastrand::Rng,
) -> Option<&'a Item> {
    let source = current.and_then(|name| items.iter().find(|i| i.matches_sample_name(name)));
    let (pool_id, pool): (String, Vec<&Item>) = match source {
        Some(src) => (
            format!("{}:{}", src.is_factory(), src.category),
            items
                .iter()
                .filter(|i| i.category == src.category && i.is_factory() == src.is_factory())
                .collect(),
        ),
        None => (
            format!("any:{KICKS}"),
            items.iter().filter(|i| i.category == KICKS).collect(),
        ),
    };
    let current_key = source.map(Item::key);
    roller.pick(&pool_id, &pool, current_key.as_deref(), rng)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_samples_render_clean_and_distinct() {
        let items = factory_items();
        assert!(items.len() >= 35, "{}", items.len());
        let mut seen: Vec<Vec<f32>> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let s = render_factory(i);
            assert_eq!(s.name, factory_sample_name(&item.category, &item.name));
            assert!(item.matches_sample_name(&s.name));
            assert!(s.len() > 100, "{}: {} samples", item.name, s.len());
            assert!(s.seconds() <= kick_core::sample::MAX_SAMPLE_SECONDS);
            let peak = s
                .left
                .iter()
                .chain(&s.right)
                .fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(
                peak.is_finite() && peak <= 1.0,
                "{}: peak {peak}",
                item.name
            );
            assert!(peak > 0.5, "{}: too quiet ({peak})", item.name);
            let head: Vec<f32> = s.left.iter().take(4800).copied().collect();
            assert!(
                !seen.contains(&head),
                "{} sounds like another one",
                item.name
            );
            seen.push(head);
        }
        let mut names: Vec<String> = items.iter().map(Item::key).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), items.len());
    }

    #[test]
    fn scan_finds_audio_by_folder() {
        let root = std::env::temp_dir().join(format!("kick-surgeon-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Kicks/deep")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        for f in [
            "a.wav",
            "Kicks/b.WAV",
            "Kicks/deep/c.flac",
            "notes.txt",
            ".hidden/d.wav",
        ] {
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let items = scan(&root);
        let found: Vec<(String, String)> = items
            .iter()
            .map(|i| (i.category.clone(), i.name.clone()))
            .collect();
        let root_name = root.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            found,
            vec![
                (root_name, "a".into()),
                ("Kicks".into(), "b".into()),
                ("Kicks".into(), "c".into()),
            ]
        );
        assert!(items[1].matches_sample_name("b.WAV"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn settings_round_trip() {
        let path =
            std::env::temp_dir().join(format!("kick-surgeon-lib-{}.json", std::process::id()));
        let mut s = Settings::default();
        s.favourites.insert("factory:Kicks/Punch 01".into());
        s.folders.push("/tmp/x".into());
        s.write(&path).unwrap();
        assert_eq!(Settings::read(&path), Some(s));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn dice_stays_in_the_category() {
        let items = factory_items();
        let mut rng = fastrand::Rng::with_seed(3);
        let mut roller = Roller::default();
        let current = factory_sample_name(CLICKS, "Blip 01");
        for _ in 0..20 {
            let pick = dice(&items, Some(&current), &mut roller, &mut rng).unwrap();
            assert_eq!(pick.category, CLICKS);
            assert_ne!(pick.name, "Blip 01");
        }
        assert_eq!(
            dice(&items, Some("unknown.wav"), &mut roller, &mut rng)
                .unwrap()
                .category,
            KICKS
        );
    }

    #[test]
    fn rolls_go_through_the_whole_category_before_repeating() {
        let items = factory_items();
        let kicks: Vec<&Item> = items.iter().filter(|i| i.category == KICKS).collect();
        let n = kicks.len();
        assert!(n > NO_REPEAT_ROLLS, "{n} kicks");
        let mut rng = fastrand::Rng::with_seed(11);
        let mut roller = Roller::default();
        let mut picks = Vec::new();
        for _ in 0..4 * n {
            let p = roller.pick("kicks", &kicks, None, &mut rng).unwrap();
            picks.push(p.key());
        }
        // Each round of n picks has every kick once...
        let first: std::collections::HashSet<_> = picks[..n].iter().collect();
        assert_eq!(first.len(), n);
        // ...and no kick comes back within NO_REPEAT_ROLLS picks, across rounds too.
        for w in picks.windows(NO_REPEAT_ROLLS + 1) {
            let set: std::collections::HashSet<_> = w.iter().collect();
            assert_eq!(set.len(), w.len(), "{w:?}");
        }
    }

    #[test]
    fn small_pools_still_avoid_the_current_sample() {
        let items = factory_items();
        let pair: Vec<&Item> = items.iter().take(2).collect();
        let mut rng = fastrand::Rng::with_seed(5);
        let mut roller = Roller::default();
        let mut current = pair[0].key();
        for _ in 0..10 {
            let p = roller
                .pick("pair", &pair, Some(&current), &mut rng)
                .unwrap();
            assert_ne!(p.key(), current);
            current = p.key();
        }
        let one: Vec<&Item> = items.iter().take(1).collect();
        let only = one[0].key();
        assert_eq!(
            roller
                .pick("one", &one, Some(&only), &mut rng)
                .map(Item::key),
            Some(only)
        );
    }
}
