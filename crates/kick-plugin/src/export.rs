//! Export (M6): the kick as a WAV file, for drag-out, "Export WAV…" and "Reveal".
//!
//! The file is what one hit at full velocity and the root pitch sounds like: the rendered kick,
//! through the FX chain with its latency taken out (so the transient is on sample 0), times
//! the output gain. 24-bit stereo at the session's sample rate.
//!
//! Drag-out writes into the Exports folder under a name that ends in a hash of the audio: the
//! same sound gives the same file, a changed sound a new one. A DAW that references the file
//! where it lies (Live does, until "Collect All and Save") so never hears it change under it.

use kick_core::{apply_fx_aligned, render_kick, FxSettings, KickPatch, StereoKick};
use std::path::{Path, PathBuf};

use crate::KickSurgeonParams;

/// Sample rate used when the plugin has not been initialised yet.
pub const FALLBACK_RATE: f32 = 48_000.0;

/// The kick as one hit sounds, at `sample_rate`.
pub fn render(params: &KickSurgeonParams, sample_rate: f32) -> StereoKick {
    render_with(
        &params.patch(),
        &params.fx.settings(),
        params.output_gain.value(),
        sample_rate,
    )
}

/// [`render`] from the patch, FX settings and output gain (linear).
pub fn render_with(patch: &KickPatch, fx: &FxSettings, gain: f32, sample_rate: f32) -> StereoKick {
    let mut kick = render_kick(patch, sample_rate);
    apply_fx_aligned(fx, sample_rate, &mut kick);
    for v in kick.left.iter_mut().chain(kick.right.iter_mut()) {
        *v *= gain;
    }
    kick
}

/// A written export.
#[derive(Debug, Clone)]
pub struct Written {
    pub path: PathBuf,
    pub seconds: f32,
    /// Peak in dBFS (before the 24-bit clamp).
    pub peak_db: f32,
}

impl Written {
    /// "Peak Time 3f2a.wav · 0.62 s · peak −0.4 dBFS"
    pub fn summary(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let clip = if self.peak_db > 0.0 { " (clipped)" } else { "" };
        format!(
            "{name} · {:.2} s · peak {:.1} dBFS{clip}",
            self.seconds, self.peak_db
        )
    }
}

/// Where drag-out puts its files.
pub fn exports_dir() -> Option<PathBuf> {
    crate::library::data_dir().map(|d| d.join("Exports"))
}

/// The file name for a kick: the preset name (made safe for any file system) and a hash of
/// the audio.
pub fn file_name(preset: &str, kick: &StereoKick, sample_rate: u32) -> String {
    let mut name: String = preset
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_().&+".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        name = "Kick".into();
    }
    let name: String = name.chars().take(48).collect();
    format!("{name} {:08x}.wav", hash(kick, sample_rate) as u32)
}

/// FNV-1a over the samples and the rate (stable across builds, unlike `DefaultHasher`).
fn hash(kick: &StereoKick, sample_rate: u32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: [u8; 4]| {
        for b in bytes {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(sample_rate.to_le_bytes());
    for (l, r) in kick.left.iter().zip(&kick.right) {
        eat(l.to_bits().to_le_bytes());
        eat(r.to_bits().to_le_bytes());
    }
    h
}

/// Writes `kick` as a 24-bit stereo WAV.
pub fn write_wav(path: &Path, kick: &StereoKick, sample_rate: u32) -> Result<Written, String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let fail = |e: hound::Error| format!("Could not write {}: {e}", path.display());
    // Write next to the target and rename, so a reader never sees half a file.
    let partial = path.with_extension("wav.part");
    let mut writer = hound::WavWriter::create(&partial, spec).map_err(fail)?;
    let max = ((1 << 23) - 1) as f32;
    for (&l, &r) in kick.left.iter().zip(&kick.right) {
        writer
            .write_sample((l.clamp(-1.0, 1.0) * max).round() as i32)
            .map_err(fail)?;
        writer
            .write_sample((r.clamp(-1.0, 1.0) * max).round() as i32)
            .map_err(fail)?;
    }
    writer.finalize().map_err(fail)?;
    std::fs::rename(&partial, path)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(Written {
        path: path.to_path_buf(),
        seconds: kick.len() as f32 / sample_rate as f32,
        peak_db: kick_core::gain_to_db(kick.peak().max(1e-9)),
    })
}

/// Renders the kick into the Exports folder (for drag-out). An identical file is reused.
pub fn to_exports(
    params: &KickSurgeonParams,
    preset: &str,
    sample_rate: f32,
) -> Result<Written, String> {
    let dir = exports_dir().ok_or("No folder for exports (HOME is not set)")?;
    to_dir(&dir, preset, &render(params, sample_rate), sample_rate)
}

fn to_dir(
    dir: &Path,
    preset: &str,
    kick: &StereoKick,
    sample_rate: f32,
) -> Result<Written, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let rate = sample_rate.round() as u32;
    let path = dir.join(file_name(preset, kick, rate));
    if path.is_file() {
        return Ok(Written {
            path,
            seconds: kick.len() as f32 / sample_rate,
            peak_db: kick_core::gain_to_db(kick.peak().max(1e-9)),
        });
    }
    write_wav(&path, kick, rate)
}

/// Shows `path` in Finder / Explorer (selected), or opens its folder.
pub fn reveal(path: &Path) -> Result<(), String> {
    let result = if cfg!(target_os = "macos") {
        let mut cmd = std::process::Command::new("open");
        if path.is_file() {
            cmd.arg("-R");
        }
        cmd.arg(path).spawn()
    } else if cfg!(target_os = "windows") {
        let mut arg = std::ffi::OsString::from(if path.is_file() { "/select," } else { "" });
        arg.push(path);
        std::process::Command::new("explorer").arg(arg).spawn()
    } else {
        let dir = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };
    result
        .map(drop)
        .map_err(|e| format!("Could not open {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kick_core::{apply_fx, db_to_gain, FxChain, KickVoice, Module};

    const SR: f32 = 48_000.0;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kick-surgeon-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Limiter and 4x Clipper on: 3 ms + 46 samples of latency in playback.
    fn fx() -> FxSettings {
        let mut fx = FxSettings::default();
        fx.set_module_on(Module::Limiter, true);
        fx.set_module_on(Module::Clipper, true);
        fx.clip.oversample = 4;
        fx.limit.lookahead_s = 0.003;
        fx
    }

    #[test]
    fn export_is_the_played_hit_without_the_fx_latency() {
        let patch = KickPatch::default();
        let settings = fx();
        let latency = settings.latency_samples(SR);
        assert_eq!(latency, 144 + 46);
        let gain = db_to_gain(-3.0);

        // Playback path: voice then chain, as the plugin plays one hit from silence.
        let parts = kick_core::render_kick_parts(&patch, SR);
        let kick = parts.as_parts();
        let mut voice = KickVoice::new(SR);
        let mut chain = FxChain::new(SR);
        chain.configure(&settings);
        chain.reset();
        voice.trigger(kick, 1.0, 1.0);
        let played: Vec<f32> = (0..kick.len() + latency)
            .map(|_| {
                let (l, r) = voice.next_sample(kick);
                chain.process(l, r).0 * gain
            })
            .collect();

        let exported = render_with(&patch, &settings, gain, SR);
        assert_eq!(exported.len(), kick.len());
        for (i, (a, b)) in exported.left.iter().zip(&played[latency..]).enumerate() {
            assert!((a - b).abs() < 1e-6, "sample {i}: {a} vs {b}");
        }
        assert!(exported.left[..48].iter().any(|v| v.abs() > 0.01));

        // Without compensation the file would start late.
        let mut late = render_kick(&patch, SR);
        apply_fx(&settings, SR, &mut late);
        assert!(late.left[..latency / 2].iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn same_sound_same_file_changed_sound_new_file() {
        let dir = temp_dir("names");
        let patch = KickPatch::default();
        let a_kick = render_with(&patch, &fx(), 1.0, SR);
        let a = to_dir(&dir, "Peak Time / 01", &a_kick, SR).unwrap();
        let again = to_dir(&dir, "Peak Time / 01", &a_kick, SR).unwrap();
        assert_eq!(a.path, again.path);
        let name = a.path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("Peak Time 01 ") && name.ends_with(".wav"),
            "{name}"
        );

        let b_kick = render_with(&patch, &fx(), 0.5, SR);
        let b = to_dir(&dir, "Peak Time / 01", &b_kick, SR).unwrap();
        assert_ne!(a.path, b.path);
        assert!(a.path.is_file() && b.path.is_file());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "no .part left");

        // The file reads back as the render, to 24-bit precision.
        let mut reader = hound::WavReader::open(&b.path).unwrap();
        assert_eq!(reader.spec().sample_rate, 48_000);
        assert_eq!(reader.spec().bits_per_sample, 24);
        let read: Vec<i32> = reader.samples::<i32>().map(Result::unwrap).collect();
        assert_eq!(read.len(), 2 * b_kick.len());
        let max = ((1 << 23) - 1) as f32;
        for (i, v) in b_kick.left.iter().enumerate() {
            assert!((read[2 * i] as f32 / max - v).abs() < 1e-6);
        }
        assert!((b.seconds - b_kick.len() as f32 / SR).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_names_are_safe() {
        let k = StereoKick {
            left: vec![0.0; 4],
            right: vec![0.0; 4],
        };
        let n = file_name("  a:b*c?/\\..  ", &k, 48_000);
        assert!(n.starts_with("a b c "), "{n}");
        assert!(file_name("", &k, 48_000).starts_with("Kick "));
        assert!(file_name(&"x".repeat(200), &k, 48_000).len() < 70);
    }
}
