## What and why

<!-- What this changes, and the problem it solves. Link the issue if there is one. -->

## How I checked it

<!-- Tests added or run; for UI or sound changes, what you tried and in which DAW. -->

## Checklist

- [ ] `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass
- [ ] No parameter ID renamed or removed, no enum reordered (see `crates/kick-plugin/src/compat.rs`)
- [ ] `docs/MANUAL.md` updated if a control changed
