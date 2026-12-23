# Kick Surgeon: plan (Rust)

Kick Surgeon is a free, GPL-licensed kick builder plugin for techno. You build a kick from up to
12 **sample layers** and three **synth layers** (click, body, rumble), shape the summed kick
with an **FX chain**, and drag the result into your DAW as a WAV. It should load in Ableton
Live (macOS and Windows), plus Bitwig, Reaper, FL Studio and Logic.

The source of truth for the interface is the design canvas "Kick builder plugin UI mockup" ([docs/ui-mockup.html](docs/ui-mockup.html))
(5 screens, dark theme). This plan follows it.

> Note: the reference product page (teknovault.com) refused automated fetches (HTTP 429), so
> feature parity with it has not been checked.

---

## 1. Status

| Done | What |
|---|---|
| ✅ | **M0**: workspace, nih-plug VST3 + CLAP, body layer (sine, pitch drop, curve, decay, drive), MIDI trigger, CI workflow, validators (pluginval strictness 10 passes; clap-validator passes except 4 nih-plug CLAP issues, see `KNOWN_ISSUES.md`) |
| ✅ | **UI shell**: dark vizia editor with the Kick · Synth · FX tabs, Synth tab as drawn (waveform, layer mix with Body fader and output meter, Body panel live), other panels dimmed with their milestone |
| ✅ | **Standalone app** (`kick-surgeon`) with Hit and Loop buttons, and the `kick-render` CLI (render to WAV) |
| ✅ | **M1: render engine**: renderer (`render_kick_into`), render thread with lock-free triple buffer, `KickVoice` playback (bit-exact at rate 1, Hermite resampling for key follow, 1.5 ms declick across buffer swaps), Key Follow toggle, `kick-render` on the same path. Render 1–3 ms, playback 0.5 µs per 512 samples; no audio-thread allocations under clap-validator and pluginval |
| ✅ | **M2: synth layers**: Click (noise/blip, tone, decay, offset, HP, width), Body (sine/tri), Rumble (4-line FDN reverb in Room/Hall/Plate, drive, 24 dB low-pass, ducking), To Kick (level, tilt, low cut, width), layer mix with On/Mute/Solo; stereo render and playback; Synth tab fully wired; display shows the rumble layer. Render 5–10 ms. Spectrum (static per layer, plus a live analyser of the output) and Envelopes views. Not yet: golden WAVs |
| ✅ | **M3: Kick tab**: 12 sample slots (WAV/FLAC/MP3 via symphonia, up to 3 s), saved in the plugin state as base64 f32 (state round-trip test); per slot start, trim, length, fades with 4 curves, volume, pitch (varispeed), low/high-pass, drive, width, mute/solo/key/lock as automatable parameters; timeline lanes (move, trim start, length by dragging), inspector with root-note estimate, compact 12-row view, Synth row in the stack, solo across synth and samples; key follow per layer (the render is split into fixed and keyed parts, played at rate 1 and at the note's rate); Phase align (±5 ms cross-correlation against the synth) and Auto gain (−1 dBFS). Full stack renders in 8 ms. Not yet: Stretch, the per-slot dice and Library (M5), file drops from Finder (nih-plug's baseview backend has no drop events), To Kick "Per layer" rows, checking a Live set reload in Live itself |
| ✅ | **M4: FX tab**: chain of 7 modules (Drive and Clipper oversampled 1–8x with half-band FIRs, EQ, Transient, Filter 12/24 dB with resonance, Glue compressor, look-ahead Limiter) in any order, as automatable parameters (`fx_order_1..7`, a switch and 4 knobs each, plus Drive oversampling); runs on the audio thread after the voice and resets on a hit from silence, so playback = `apply_fx(render)` bit for bit (tested); FX tab with chain bar, cards (curve, knobs, drag-to-reorder on chips and card titles, move/remove/add, bypass), Output strip (before/after, peak, LUFS, clip preview), Output and Velocity knobs; `kick-render --fx-*`. All modules on: ~150 µs per 512 samples (4x clip); Limiter alone 8 µs. Aliasing tests for Drive and Clipper (8x: the 13 kHz fold-back of a clipped 7 kHz sine stays under −50 dB). Also fixed: the sample file dialog crashed the standalone (nested modal loop inside a baseview event); it now opens without blocking and decodes off the GUI thread. Not yet: Drive types (tube/fold), reporting the FX latency (≤ ~4 ms) to the host |
| ✅ | **M5: presets and library**: presets are nih-plug `PluginState`s (all parameters plus the samples, without the editor size) loaded with `GuiContext::set_state`; 32 factory presets in 7 categories, written as edits to the default by parameter ID (a test checks every ID, type and range); user presets as `.kspreset` JSON in the user folder (save with a name field, rescan, delete with a confirm click); browser page (categories, grid), ‹ › within the category, A/B, Randomise (musical ranges; respects L on each slot and on the Synth row, new `synth_lock`). Sample library panel in the Kick tab: 39 factory samples that are recipes for our own engine, rendered on demand (no binary assets, provenance by construction); My samples from the user's Samples folder plus added folders (category = subfolder); favourites and folders in `library.json`; search, categories, preview on the audio thread (outside the FX chain; the editor frees old previews, never the audio thread), drag onto a slot row, + to the next free slot, RND per slot (same category, keeps the settings). Not yet: renaming user presets, a "modified" marker, Randomise picking new samples, file drops from Finder |

## 2. The interface (from the mockup)

All screens are 1200×800 and share a header: logo, preset browser (‹ name ›), A/B, Randomise,
Save, **Drag kick to DAW**. Under it, three tabs.

**Kick tab: sample layers** (the main screen)
- Up to **12 sample slots** (6 shown, or 12 compact rows with "Show 12 slots"). Each row: name,
  file, mute, solo, lock (kept when randomising), key follow, random sample.
- Each clip sits on a **0–600 ms timeline**: drag to move, drag the edges to trim, dashed
  fade-in and fade-out.
- **Inspector** for the selected layer: volume, pitch, stretch, offset, filters, drive,
  width, fade curves; Replace sample.
- Bottom: the **summed kick**, phase align, auto gain, output meter.
- **Library** side panel: search, Factory / My samples / Favourites, categories, preview, drag
  a sample onto a layer.
- A synth layer sent from the Synth tab sits in the stack like any sample.

**Synth tab: synth layers**
- Display: waveform / spectrum / envelopes, with body, rumble and pitch-envelope traces.
- **Layer mix**: fader, mute and solo for Click, Body, Rumble, plus the output meter.
- Panels: **Click** (noise/blip/sample), **Body** (sine/tri/key track), **Rumble**
  (room/hall/plate), **To Kick** (level, tilt, low cut, width; send to the Kick tab as one
  layer or one per layer).

**FX tab**
- **Chain** of modules on the summed kick, in processing order: drag to reorder, + Add module.
- Module cards: on/off, a curve showing what the module does, four knobs.
- **Output**: the kick before (grey) and after (black) the chain, meter, **Clip preview**
  (plays it as it will export).

## 3. Architecture: render, then play

The big change from the first plan: the kick is a **one-shot that is rendered, not
synthesised live per note**. Every layer (synth and sample), the timeline edits and the FX
chain are rendered into a single kick buffer, and the audio thread plays that buffer.

```
          ┌─ Synth layers (Click, Body, Rumble) ─► To Kick ─┐
params ──►│                                                  ├─► sum ─► phase align ─► auto gain ─► FX chain ─► KICK BUFFER
          └─ Sample slots 1–12 (move, trim, fade, inspector) ┘                                                   │
                                                                                                                   ▼
MIDI note ───────────────────────────────────────────────────────────────────► voice: play buffer (key follow = resample) ─► out
```

Why:
- The mockup's features are offline by nature: timeline, trim, stretch, phase align, auto gain,
  "Clip preview plays it as it will export", and drag-out of the WAV.
- What you hear always equals what you export. Golden tests compare one buffer.
- The audio thread stays trivial and cheap (buffer playback plus a declick), so 16 instances
  in Live cost almost nothing.

How:
- A **render thread** (nih-plug `BackgroundTask`) re-renders when a parameter or sample
  changes, debounced (~30 ms), into a spare buffer. The audio thread swaps buffers lock-free
  at the next hit (triple buffer).
- **Trade-off**: automating a parameter changes the *next* hit, not a hit already sounding.
  That is how one-shot kick tools behave, and it suits a kick. Output gain and velocity stay
  realtime.
- Key follow: the voice resamples the buffer (windowed-sinc or cubic) by the note's offset
  from the root key.
- Sample rate change: re-render at the new rate.

Crates:

```
crates/
├─ kick-core/     DSP: synth layers, sample layer processing, FX modules, the renderer
├─ kick-plugin/   nih-plug wrapper, voice/playback, render thread, state, vizia editor
├─ kick-render/   CLI: render a preset to WAV (tests, golden files)
└─ (later) kick-library/  sample library index, search, favourites
```

## 4. Sound engine detail

**Synth layers** (rendered at the session rate, 2–4× oversampled where they distort)
- *Body*: sine / triangle, pitch drop (start, end, sweep, curve), decay, drive, key track.
- *Click*: noise burst, sine blip, or a sample; tone, decay, level, timing offset, high-pass, width.
- *Rumble*: body → reverb (room/hall/plate, FDN) → distortion → low-pass, ducked under the hit;
  send, decay, drive, low-pass, duck, release.
- *To Kick*: level, tilt EQ, low cut, width; output as one layer or one per layer into the stack.

**Sample slots** (×12)
- Load WAV/AIFF/FLAC (`symphonia`) on a background thread, resample to the session rate.
- Timeline: position (0–600 ms), trim in/out, fade-in/out with curve.
- Inspector: volume, pitch (resample), stretch (time-stretch without pitch change; start with a
  simple granular/WSOLA, it only needs to work on short one-shots), offset, HP/LP filters,
  drive, width.
- Mute, solo, key follow, lock, random sample (from the same library category).

**Stack**
- Phase align: shift each layer's start to maximise correlation with the body (or the first
  layer) in the low band, to stop low-end cancellation.
- Auto gain: normalise the summed kick to a target peak or LUFS.

**FX modules** (first set; each has on/off, a curve, four knobs)
- Saturator (tanh / tube / fold), EQ (low shelf, bell, high shelf), Compressor, Transient
  shaper, Glue (bus compressor), Clipper, Limiter. Oversampling in the nonlinear ones.

**Rules**: no allocations or locks on the audio thread; deterministic renders (seeded noise);
denormals flushed; the render thread may allocate.

## 5. Milestones

| # | Milestone | Deliverable | Done when |
|---|---|---|---|
| M0 | ✅ Scaffold | Workspace, body layer, VST3/CLAP, CI, validators | Loads in Ableton, validators pass |
| — | ✅ UI shell | Dark editor, tabs, Synth tab, standalone app | Matches the Synth tab mockup |
| ✅ M1 | Render engine | Renderer + render thread, buffer playback voice with declick, key follow, `kick-render` on the same path | Hit in Live = exported WAV (bit-exact); automation updates the next hit; no allocations on the audio thread |
| ✅ M2 | Synth layers | Click, Rumble, Body options (tri, key track), To Kick, layer mix (faders, mute, solo), Spectrum/Envelopes views | Synth tab fully live; golden tests for each layer |
| ✅ M3 | Kick tab | 12 sample slots, file loading, timeline (move, trim, fades), inspector, compact 12-row view, phase align, auto gain, summed-kick view | A kick built from samples + synth layer; state (with samples) survives a Live set reload |
| ✅ M4 | FX tab | Module chain with reorder and add, the first 7 modules, before/after view, clip preview | FX in the render; no aliasing above threshold |
| ✅ M5 | Presets & library | Preset browser, A/B, randomise with locks, sample library panel (search, categories, favourites, preview), factory presets and samples | 30+ factory presets; drag from library to slot |
| **M6** | **Export & AU** | **Drag kick to DAW** (WAV drag-out), AUv2 via clap-wrapper, nih-plug CLAP fixes | Drag into Live's Drum Rack works; `auval` passes |
| M7 | Release | Signed, notarized macOS build, Windows build, docs | v1.0 on GitHub Releases |

The editor shows each unfinished feature dimmed with the milestone above, so the badges
must follow this table.

## 6. Testing strategy

### 6.1 Automated (every commit, CI)
1. **DSP unit tests** (`kick-core`): pitch envelope targets, curve shapes, envelope timings,
   no NaN/Inf, block-size independence, retrigger without clicks (done for the body layer).
2. **Render tests**: the realtime voice and the offline renderer produce the same samples; a
   render is deterministic; re-render after a sample-rate change matches a direct render.
3. **Golden renders**: `kick-render` renders each factory preset at 44.1, 48 and 96 kHz and
   compares to stored WAVs with an RMS tolerance.
4. **Property tests** (`proptest`): random parameter sets, timelines and buffer sizes never
   produce NaN or exceed the clipper ceiling.
5. **Sample loading**: corrupt, empty, huge, mono/stereo, 8–32-bit, odd sample rates; never
   panics, never blocks the audio thread.
6. **State**: save → load round trip with 12 loaded samples; state size stays under a limit;
   loading old state versions still works.
7. **Realtime safety**: `assert_process_allocs` in debug builds.
8. **Benchmarks** (`criterion`): render time of a full 12-layer + FX kick (target < 50 ms) and
   audio-thread cost per block.
9. **Format validators**: pluginval strictness 10 (VST3, AU), clap-validator, Steinberg
   `validator`, `auval`. Run with `scripts/validate.sh`; in CI on macOS.

### 6.2 Host integration: Ableton Live (manual checklist, per release)
Setup: `./scripts/install-mac.sh`, then in Live *Settings → Plug-Ins → Use VST3 Plug-In
System Folders* and **Rescan**.

- [ ] Loads on a MIDI track and **inside a Drum Rack pad**; triggers from clips and keyboard
- [ ] Key follow tunes the kick to the played note
- [ ] Automation of every exposed parameter; changes apply on the next hit
- [ ] Save the Live set, close Live, reopen: parameters, **loaded samples**, FX chain order and
      editor size restore
- [ ] Sample rate 44.1/48/96 kHz and buffer 32–2048: sound unchanged, no clicks
- [ ] **Freeze / Flatten** and **Export Audio** match realtime playback
- [ ] **Drag kick to DAW** onto an audio track and onto a Drum Rack pad
- [ ] Dragging a sample from Live's browser or Finder onto a slot
- [ ] 16 instances: CPU acceptable, editor opens and closes repeatedly without leaks
- [ ] Fast retriggers (1/32 at 180 BPM): no clicks, no stuck notes
- [ ] Windows: same checklist

### 6.3 Other hosts (smoke test)
| Host | Format | Focus |
|---|---|---|
| Bitwig | CLAP | State, modulation, drag-out |
| Reaper | CLAP/VST3/AU | Scriptable offline render for host-render tests |
| Logic Pro | AU | AU validation, drag-out |
| FL Studio | VST3 | Drag-out, offline render |

### 6.4 Without a DAW
- Standalone app: `cargo run -p kick_plugin --bin kick-surgeon --release` (Hit / Loop buttons).
- Render to WAV: `cargo run -p kick-render --release -- --bpm 130 --out loop.wav`.

## 7. CI / release pipeline (GitHub Actions)
- Matrix: macOS (universal), Windows, Linux. Steps: fmt, clippy `-D warnings`, tests, golden
  renders, bundle, validators (macOS).
- On a tag: Developer ID signing, notarisation, zips on GitHub Releases.

## 8. Risks and decisions
- **Drag-and-drop in plugin windows** (biggest risk). The window layer under vizia (baseview)
  has limited drag-and-drop: dropping files *into* the plugin, and especially dragging a WAV
  *out* to the DAW, need platform code (macOS `NSDraggingSource`, Windows OLE `DoDragDrop`).
  Spike this early (before M3), with a fallback: "Export WAV…" plus "Reveal in Finder".
- **Render latency**: a heavy 12-layer + FX render must stay well under 100 ms so edits feel
  instant. Budget and benchmark from M1; render the cheap preview first if needed.
- **State size**: embedding 12 samples in the plugin state keeps Live sets portable but makes
  them bigger. Decision: embed samples up to a size cap (one-shots are small), reference larger
  files by path.
- **Factory samples and presets** must be original or CC0 with recorded provenance; nothing
  copied from commercial packs or the reference product.
- **nih-plug maintenance**: pinned commit; CLAP state fixes carried in a small fork (M6).
  Fallback: `clack` + clap-wrapper.
- **AU** via clap-wrapper (C++/CMake). Live does not need it.
- **GPL-3.0** because of nih-plug's VST3 bindings.

## 9. Next step
**Beta (0.9.0-beta.1), closed, macOS first.** Done: version and BETA label, LICENSE,
parameter IDs frozen with a saved beta state checked by tests (`compat.rs`), README for users
and `docs/MANUAL.md`. Since M6 also: Randomise styles, + Samples with no-repeat rolls,
Chaos (pitch, FX order) and its dice. Release: `scripts/release-mac.sh` builds a universal (arm64 + x86_64)
VST3, CLAP and app, sets the bundle IDs and versions, signs ad hoc, adds `Install.command`,
and zips it into `dist/` (CI does the same on a `v*` tag). Left for the beta: a project
save/reopen pass in Live, Bitwig and Reaper (6.2), the CLAP
state fixes, a GitHub repository and release.

**Backlog (from beta feedback).**
- [ ] Windows installer: Inno Setup script (`installer/windows/kick-surgeon.iss`) and
  `scripts/release-windows.sh` (VST3 and CLAP in Common Files, the app in Program Files, each
  optional, uninstaller); CI builds it on every push and a tag publishes it. Left: trying it
  on a PC.
- [x] Kick clone (`kick_core::fit`, Synth tab "Clone…", `kick-render --clone`): onset cut,
  first guess from the pitch track and level envelope, then pattern search with paired moves
  and restarts over 14 parameters (body, click, rumble), comparing coarse and fine
  spectrograms, pitch curve and envelope. About 3 s for 1,200 renders. On kicks the synth
  made: 82–89 % match (end pitch and decay exact, rumble level within 0.5 dB); on processed
  or layered kicks 45–67 %, where "+ Attack" layers the reference's own attack.
- [x] FX oversampling for the whole chain (`fx_os_all`: Per module or 1x–8x, for Drive and
  Clipper, the modules that distort).
- [x] Finer tuning: Note row (note + cents, ◀ ▶ semitone, Shift cent), Tune Snap
  (`tune_snap`), End/Start Pitch take typed notes.

**M6: export and AU.** Done: **Drag kick to DAW** on macOS (`NSDraggingSource` on the view
under the mouse; the file goes to `Exports/` named by preset and a hash of the audio),
"Export…" and "Reveal", and FX latency compensation in the export (the transient is on
sample 0), and a constant latency reported to the host (the most the FX chain can have,
about 5 ms; the output is padded up to it, so turning a knob never makes the host restart
the plugin). Next: AUv2 via clap-wrapper, the nih-plug CLAP state fixes, Windows OLE
`DoDragDrop`. Left over: Stretch and Per-layer rows (M3).
