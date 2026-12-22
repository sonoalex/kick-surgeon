//! Compatibility guards from the first beta on: projects and presets saved by testers must keep
//! loading with the same sound.
//!
//! Rules for every later version:
//! - Never rename or remove a parameter ID, never change its type, never reorder an enum's
//!   variants (states store an enum as its index). New parameters and new variants at the end
//!   are fine.
//! - A change that cannot follow these rules needs a migration in `Plugin::filter_state`
//!   (`lib.rs`), keyed on `PluginState::version`, and a deliberate update of the files in
//!   `crates/kick-plugin/compat/`.
//!
//! The files are written when missing; `KS_UPDATE_COMPAT=1 cargo test` rewrites them.

#[cfg(test)]
mod tests {
    use crate::params::KickSurgeonParams;
    use crate::presets;
    use crate::samples::SampleBank;
    use nih_plug::prelude::*;
    use nih_plug::wrapper::state::{ParamValue, PluginState};
    use std::path::PathBuf;

    fn compat_file(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("compat")
            .join(name)
    }

    /// Writes `text` when the file is missing or an update was asked for; true if it did.
    fn write_if_needed(path: &PathBuf, text: &str) -> bool {
        if path.exists() && std::env::var_os("KS_UPDATE_COMPAT").is_none() {
            return false;
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        eprintln!("wrote {}", path.display());
        true
    }

    /// One line per parameter: ID, kind and, for enums and switches, the value names in order.
    fn describe_params() -> String {
        let params = KickSurgeonParams::default();
        let mut lines: Vec<String> = params
            .param_map()
            .into_iter()
            .map(|(id, ptr, _)| {
                // SAFETY: `params` outlives the pointers.
                unsafe {
                    match ptr {
                        ParamPtr::FloatParam(_) => format!("{id} float"),
                        ParamPtr::IntParam(_) => format!("{id} int"),
                        ParamPtr::BoolParam(_) => format!("{id} bool"),
                        ParamPtr::EnumParam(_) => {
                            let steps = ptr.step_count().unwrap_or(0);
                            let names: Vec<String> = (0..=steps)
                                .map(|i| {
                                    ptr.normalized_value_to_string(
                                        i as f32 / steps.max(1) as f32,
                                        false,
                                    )
                                })
                                .collect();
                            format!("{id} enum {}", names.join(" | "))
                        }
                    }
                }
            })
            .collect();
        lines.sort();
        lines.join("\n") + "\n"
    }

    /// Every parameter frozen in `compat/params.txt` is still there, with the same kind and
    /// enum values in the same order. New parameters may be added (and get added to the file).
    #[test]
    fn parameter_ids_are_frozen() {
        let path = compat_file("params.txt");
        let now = describe_params();
        if write_if_needed(&path, &now) {
            return;
        }
        let frozen = std::fs::read_to_string(&path).unwrap();
        let current: Vec<&str> = now.lines().collect();
        let broken: Vec<&str> = frozen
            .lines()
            .filter(|l| !l.is_empty() && !current.contains(l))
            .collect();
        assert!(
            broken.is_empty(),
            "parameters changed since the first beta (renamed, removed, retyped or enum \
             reordered); saved projects would break. Add a migration in filter_state, then \
             KS_UPDATE_COMPAT=1. Changed:\n{}",
            broken.join("\n")
        );
        let added = current.iter().filter(|l| !frozen.contains(*l)).count();
        if added > 0 {
            // New parameters are fine: freeze them too.
            std::fs::write(&path, &now).unwrap();
        }
    }

    /// A state like the ones testers save: a randomised kick with a sample in slot 4.
    fn beta_state() -> PluginState {
        let mut state = presets::default_state();
        let mut rng = fastrand::Rng::with_seed(1);
        let hard = presets::STYLES.iter().find(|s| s.name == "Hard").unwrap();
        presets::randomise(&mut state, hard, &mut rng);
        presets::chaos(
            &mut state,
            presets::Chaos {
                pitch: true,
                fx: true,
            },
            &mut rng,
        );
        let x: Vec<f32> = (0..240).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let sample = kick_core::Sample::new("beta.wav", 48_000.0, x.clone(), x);
        presets::replace_samples(&mut state, &[(3, sample.into())]);
        state.version = env!("CARGO_PKG_VERSION").to_string();
        state
    }

    /// The state saved by the first beta still parses, every value fits a current parameter of
    /// the same kind, and its sample comes back.
    #[test]
    fn first_beta_state_still_loads() {
        let path = compat_file("state-0.9.0-beta.1.json");
        write_if_needed(&path, &serde_json::to_string_pretty(&beta_state()).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        let state: PluginState = serde_json::from_str(&text).expect("the state parses");
        assert_eq!(state.version, "0.9.0-beta.1");

        let params = KickSurgeonParams::default();
        let map: std::collections::BTreeMap<String, ParamPtr> = params
            .param_map()
            .into_iter()
            .map(|(id, ptr, _)| (id, ptr))
            .collect();
        for (id, value) in &state.params {
            let ptr = map.get(id).unwrap_or_else(|| panic!("{id} is gone"));
            let ok = matches!(
                (ptr, value),
                (ParamPtr::FloatParam(_), ParamValue::F32(_))
                    | (ParamPtr::BoolParam(_), ParamValue::Bool(_))
                    | (
                        ParamPtr::EnumParam(_) | ParamPtr::IntParam(_),
                        ParamValue::I32(_)
                    )
            );
            assert!(ok, "{id}: {value:?} no longer fits");
        }
        let bank: SampleBank = serde_json::from_str(&state.fields["samples"]).unwrap();
        assert_eq!(bank.used(), 1);
        assert_eq!(bank.slots[3].as_ref().unwrap().len(), 240);
    }
}
