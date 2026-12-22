# Kick Surgeon: notes for Claude

## Commits

- Do not add a `Co-Authored-By: Claude ...` trailer (or any other Claude attribution) to
  commit messages or pull requests. Commits are authored by the repository owner only.
- Commit only when asked. Author email for this repo: the GitHub noreply address set in
  `git config user.email`, never a work address.

## Before changing a parameter

Parameter IDs, types and enum orders are frozen since 0.9.0-beta.1 so saved projects keep
loading. Read `crates/kick-plugin/src/compat.rs` first.

## Checks

```sh
cargo fmt && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
./scripts/validate.sh        # after bundling: clap-validator and pluginval
```
