# Known issues

## nih-plug CLAP wrapper (upstream, pinned rev `de42101`)

These affect the **CLAP** build only. The VST3 build (used by Ableton Live) passes pluginval at
strictness 10.

1. **Crash on corrupt state** (`state-invalid-random`). `ext_state_load` in
   `src/wrapper/clap/wrapper.rs` trusts the 8-byte length prefix and calls
   `Vec::with_capacity(length)`. Random data asks for exabytes and the process aborts.
   Hosts only hand back state we saved ourselves, so this needs a corrupt project file.
   Fix: reject lengths above a sane limit (e.g. 64 MiB) before allocating.
2. **No params rescan after state load** (`state-reproducibility-*`). State loads correctly,
   but the wrapper does not call `clap_host_params.rescan(CLAP_PARAM_RESCAN_VALUES)`, which
   clap-validator 0.4 requires.

Plan: carry both fixes in a small fork of nih-plug (via `[patch]` in `Cargo.toml`) and offer
them upstream. Until then `scripts/validate.sh` and CI exclude these four tests.

## Not yet validated
- Steinberg's VST3 `validator`: needs the VST3 SDK built with CMake.
- Windows and Linux hosts.
