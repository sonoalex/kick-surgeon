#!/usr/bin/env bash
# Builds Kick Surgeon and installs it into the user plug-in folders that Ableton Live,
# Bitwig, Reaper etc. scan on macOS.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo xtask bundle kick_plugin --release

VST3_DIR="$HOME/Library/Audio/Plug-Ins/VST3"
CLAP_DIR="$HOME/Library/Audio/Plug-Ins/CLAP"
mkdir -p "$VST3_DIR" "$CLAP_DIR"

for bundle in "Kick Surgeon.vst3:$VST3_DIR" "Kick Surgeon.clap:$CLAP_DIR"; do
  name="${bundle%%:*}"; dest="${bundle#*:}"
  rm -rf "$dest/$name"
  cp -R "target/bundled/$name" "$dest/"
  # Local builds are ad-hoc signed; make sure Gatekeeper does not block them.
  xattr -dr com.apple.quarantine "$dest/$name" 2>/dev/null || true
  codesign --force --deep -s - "$dest/$name"
  echo "Installed $dest/$name"
done

echo
echo "Ableton Live: Settings > Plug-Ins > turn on 'Use VST3 Plug-In System Folders', then Rescan."
