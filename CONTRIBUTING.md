# Contributing to Kick Surgeon

Thanks for helping. Kick Surgeon is a small project, so the rules are few, but they matter:
people's projects depend on the plug-in loading the same way tomorrow.

## Ways to help

- **Try the beta and report what breaks**: a crash, a DAW that misbehaves, a sound that is
  wrong. Use the [bug report](https://github.com/sonoalex/kick-surgeon/issues/new?template=bug_report.yml).
- **Sound feedback**: a factory preset or a Randomise style that does not sound like its
  name. Attach the exported WAV or the `.kspreset`.
- **Presets**: factory presets live in `crates/kick-plugin/src/presets.rs` as edits to the
  default kick, by parameter ID. A test checks every ID, type and range.
- **Code**: fixes, Windows and Linux testing, and the [roadmap](README.md#roadmap) items.
  For anything bigger than a fix, open an issue first so we can agree on the approach.

## Setup

```sh
git clone https://github.com/sonoalex/kick-surgeon.git && cd kick-surgeon
cargo test --workspace
cargo run -p kick_plugin --bin kick-surgeon --release   # the standalone app
```

You need [Rust](https://rustup.rs) (stable); on macOS also `xcode-select --install`; on
Linux the packages listed in `.github/workflows/ci.yml`.

## Before you open a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

If you touched the plug-in itself (not just the engine), also bundle and validate:

```sh
cargo xtask bundle kick_plugin --release
./scripts/validate.sh            # needs clap-validator and pluginval in tools/ (see README)
```

## The rules that protect users' projects

Saved projects and presets store every parameter by its ID. So:

- **Never rename or remove a parameter ID, change its type, or reorder an enum's
  variants.** Add new parameters and new enum variants at the end instead.
- If a change cannot follow that rule, it needs a migration in `Plugin::filter_state` keyed on
  the saved version, and a deliberate update of `crates/kick-plugin/compat/`. The tests in
  `crates/kick-plugin/src/compat.rs` fail until you do both.
- **Nothing on the audio thread allocates or locks.** The render runs on its own thread; the
  audio thread only plays buffers. A debug build with the `assert_process_allocs` feature
  catches allocations.

## Code layout

| Where | What |
|---|---|
| `crates/kick-core` | The sound engine: pure DSP, no plug-in or GUI code, unit-tested. New sound features start here. |
| `crates/kick-plugin` | nih-plug wrapper: parameters, render thread, editor (VIZIA), presets, library, export. |
| `crates/kick-render` | Command-line renderer, handy for listening to engine changes without a DAW. |
| `docs/MANUAL.md` | User reference. Update it when you change what a control does. |

## Pull requests

- Keep a pull request to one change, with a message that says what it does and why.
- Add or update tests for engine changes (`kick-core`); describe how you checked UI changes.
- Update `docs/MANUAL.md` (and the README if it is user-visible).

By contributing you agree that your work is licensed under the project's
[GPL-3.0-or-later](LICENSE) licence.

## Releasing (maintainers)

1. Set the version in the root `Cargo.toml` (e.g. `0.9.0-beta.2`) and run `cargo test` (the
   lock file updates).
2. Write the notes in `docs/releases/v<version>.md` (optional: without it, GitHub generates
   them from the commits).
3. Commit, then tag and push:

   ```sh
   git tag -a v0.9.0-beta.2 -m "Kick Surgeon 0.9.0-beta.2"
   git push origin main v0.9.0-beta.2
   ```

CI checks that the tag matches `Cargo.toml`, builds the universal macOS zip and the Windows
installer and zip, and publishes the GitHub Release with them. A version with a `-` (beta,
rc) is marked as a pre-release. `./scripts/release-mac.sh` builds the macOS zip locally;
`scripts/release-windows.sh` builds the Windows files (Git Bash, with Inno Setup 6).
