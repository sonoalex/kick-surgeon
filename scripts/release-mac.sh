#!/usr/bin/env bash
# Builds the macOS release: universal (Apple Silicon + Intel) VST3, CLAP and standalone app,
# with an installer, in dist/Kick-Surgeon-<version>-macOS.zip.
#
# Needs both Rust targets: rustup target add aarch64-apple-darwin x86_64-apple-darwin
# The bundles are signed ad hoc (not notarised): see Install.command for what testers do.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
SHORT="${VERSION%%-*}"                     # 0.9.0-beta.1 -> 0.9.0 (Apple wants numbers)
NAME="Kick Surgeon"
ID="dev.kicksurgeon.kicksurgeon"
OUT="dist/Kick-Surgeon-$VERSION-macOS"
ZIP="dist/Kick-Surgeon-$VERSION-macOS.zip"
PLIST=/usr/libexec/PlistBuddy

echo "== Kick Surgeon $VERSION"
rm -rf "$OUT" "$ZIP"
mkdir -p "$OUT"

# Our identity and version in a bundle's Info.plist (nih-plug writes generic ones), then sign.
brand() {
  local bundle="$1" id="$2"
  local info="$bundle/Contents/Info.plist"
  $PLIST -c "Set :CFBundleIdentifier $id" "$info"
  $PLIST -c "Set :CFBundleShortVersionString $SHORT" "$info"
  $PLIST -c "Set :CFBundleVersion $VERSION" "$info"
  $PLIST -c "Set :NSHumanReadableCopyright GPL-3.0-or-later, Kick Surgeon contributors" "$info"
  codesign --force --deep -s - "$bundle"
}

echo "== plug-ins (universal)"
cargo xtask bundle-universal kick_plugin --release
for ext in vst3 clap; do
  cp -R "target/bundled/$NAME.$ext" "$OUT/"
  brand "$OUT/$NAME.$ext" "$ID.$ext"
done

echo "== standalone app (universal)"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release -p kick_plugin --bin kick-surgeon --target "$target"
done
APP="$OUT/$NAME.app"
mkdir -p "$APP/Contents/MacOS"
lipo -create -output "$APP/Contents/MacOS/kick-surgeon" \
  target/aarch64-apple-darwin/release/kick-surgeon \
  target/x86_64-apple-darwin/release/kick-surgeon
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>kick-surgeon</string>
  <key>CFBundleIdentifier</key><string>$ID.app</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$SHORT</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>GPL-3.0-or-later, Kick Surgeon contributors</string>
</dict>
</plist>
EOF
codesign --force --deep -s - "$APP"

echo "== installer and docs"
cat > "$OUT/Install.command" <<'EOF'
#!/bin/bash
# Kick Surgeon installer: copies the plug-ins into your user plug-in folders and the app into
# Applications, and lifts macOS's download block (the beta is not notarised by Apple yet).
set -e
cd "$(dirname "$0")"
VST3="$HOME/Library/Audio/Plug-Ins/VST3"
CLAP="$HOME/Library/Audio/Plug-Ins/CLAP"
APPS="$HOME/Applications"
mkdir -p "$VST3" "$CLAP" "$APPS"
for item in "Kick Surgeon.vst3:$VST3" "Kick Surgeon.clap:$CLAP" "Kick Surgeon.app:$APPS"; do
  name="${item%%:*}"; dest="${item#*:}"
  rm -rf "$dest/$name"
  cp -R "$name" "$dest/"
  xattr -dr com.apple.quarantine "$dest/$name" 2>/dev/null || true
  echo "Installed $dest/$name"
done
echo
echo "Done. Rescan plug-ins in your DAW (Ableton Live: Settings > Plug-Ins > Use VST3"
echo "Plug-In System Folders, then Rescan). The app is in your Applications folder."
EOF
chmod +x "$OUT/Install.command"

cat > "$OUT/READ ME.txt" <<EOF
Kick Surgeon $VERSION (beta) for macOS 11 or later, Apple Silicon and Intel.

INSTALL
1. Right-click "Install.command" and choose Open, then Open again.
   (macOS asks because the beta is not notarised by Apple yet. The installer copies the
   VST3 and CLAP into your user plug-in folders and the app into ~/Applications, and
   unblocks them.)
2. Rescan plug-ins in your DAW. Kick Surgeon is an instrument: put it on a MIDI track.

Or by hand: copy "Kick Surgeon.vst3" to ~/Library/Audio/Plug-Ins/VST3 and
"Kick Surgeon.clap" to ~/Library/Audio/Plug-Ins/CLAP, then in Terminal:
  xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/VST3/"Kick Surgeon.vst3" ~/Library/Audio/Plug-Ins/CLAP/"Kick Surgeon.clap"

The app ("Kick Surgeon.app") plays the kick without a DAW: Space or Hit, Loop.

Manual, known issues and how to report a bug: see the project's README and docs/MANUAL.md.
Licence: GPL-3.0-or-later (LICENSE).
EOF
cp LICENSE "$OUT/LICENSE.txt"

echo "== zip"
(cd dist && ditto -c -k --keepParent "$(basename "$OUT")" "$(basename "$ZIP")")
shasum -a 256 "$ZIP" | tee "$ZIP.sha256"
for f in "$OUT/$NAME.vst3/Contents/MacOS/$NAME" "$OUT/$NAME.clap/Contents/MacOS/$NAME" \
         "$APP/Contents/MacOS/kick-surgeon"; do
  lipo -info "$f"
done
du -h "$ZIP"
