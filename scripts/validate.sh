#!/usr/bin/env bash
# Runs the plug-in validators against target/bundled. Expects the tools in ./tools
# (see README) or on PATH.
set -uo pipefail
cd "$(dirname "$0")/.."

CLAP_VALIDATOR="${CLAP_VALIDATOR:-$(command -v clap-validator || echo tools/clap-validator/clap-validator)}"
PLUGINVAL="${PLUGINVAL:-$(command -v pluginval || echo tools/pluginval/pluginval.app/Contents/MacOS/pluginval)}"

# Known failures inside nih-plug's CLAP wrapper (see KNOWN_ISSUES.md), excluded until patched.
CLAP_EXCLUDE='state-invalid-random|state-reproducibility-(basic|buffered|binary)'

status=0
echo "== clap-validator"
"$CLAP_VALIDATOR" validate --hide-output --only-failed -x "$CLAP_EXCLUDE" "target/bundled/Kick Surgeon.clap" || status=1
echo "== pluginval (VST3, strictness 10)"
"$PLUGINVAL" --strictness-level 10 --validate-in-process --validate "target/bundled/Kick Surgeon.vst3" || status=1
exit $status
