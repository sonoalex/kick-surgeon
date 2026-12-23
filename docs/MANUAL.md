# Kick Surgeon manual

The full reference. For installing and a first kick, see the [README](../README.md).

- [How it works](#how-it-works)
- [The window](#the-window)
- [1 · Synth](#1--synth-click-body-rumble)
- [Kick clone](#kick-clone)
- [2 · Layers](#2--layers-synth--up-to-12-samples)
- [3 · FX](#3--fx-effects-on-the-summed-kick)
- [Presets, A/B, Randomise and Chaos](#presets-ab-randomise-and-chaos)
- [Sample library](#sample-library)
- [Export and drag to the DAW](#export-and-drag-to-the-daw)
- [Keyboard and mouse](#keyboard-and-mouse)
- [Parameters](#parameters)
- [kick-render](#kick-render-kicks-to-wav-from-the-command-line)

## How it works

Kick Surgeon renders the whole kick (synth layers plus samples) into a buffer on a background
thread whenever you change something, and every MIDI note plays that buffer back through the
FX chain. A full kick renders in 5–16 ms. So:

- what you hear on a hit is exactly what you export or drag out;
- render settings (synth, slots) apply from the **next hit**; FX, Key Follow, Velocity and
  Output act immediately;
- every note-on restarts the kick (it is a one-shot instrument, monophonic by design).

The signal flows left to right through the numbered tabs: **1 Synth → 2 Layers → 3 FX →
Out**. Each tab shows a one-line summary of its state under its name.

## The window

- **Header**: the preset bar (‹ name ›, A / B, Randomise, Style, + Samples, Chaos, ↻, Save).
- **Display**: the kick as **Waveform**, **Spectrum** (each layer, plus a live analyser of
  the output in green while it plays) or **Envelopes**. Click it to play the kick.
- **Tabs** 1–3 and their pages.
- **Bottom bar**: Undo / Redo, the last export, **Drag to DAW**, **Export…**, **Reveal**,
  **Hit**, **Loop** and its tempo (drag the BPM number up or down, Shift for fine, scroll,
  double-click for 128; 60–200 BPM).

The window can be resized from its bottom-right corner; the size is saved with the project.

## 1 · Synth: Click, Body, Rumble

Three synth layers and a bus:

- **Click**: a short noise burst or sine blip for the attack (tone, decay, offset against the
  body, high-pass, stereo width).
- **Body**: the pitched kick: a sine or triangle sweeping from **Start Pitch** to **End
  Pitch**, with sweep time, curve, decay and drive. **Key track** makes the synth follow the
  played note (the root is End Pitch).
  The **Note** row shows the kick's note (End Pitch as a note and cents, e.g. F1 +3¢): ◀ ▶
  move it a semitone and land on the note (Shift: one cent), and **Snap** keeps it on the
  nearest semitone whatever the End knob says. In the host you can type the pitch as a note
  (`F1`, `A#0 +20`, `Gb1 -15c`) or in hertz.
- **Rumble**: a reverb tail fed by the body (Room, Hall or Plate), driven, low-passed and
  ducked under the body: the techno rumble.
- **To Kick**: level, tilt EQ, low cut and width of the summed synth layers.

The **layer mix** has a fader, mute and solo for each layer and the output meter.

## Kick clone

**Clone…** (Synth tab, above the display) asks for a kick (WAV, FLAC or MP3) and sets the
synth to sound like it. It takes a couple of seconds:

1. The file is cut to the hit (from its onset, up to 1.2 s) and summed to mono.
2. A first guess comes from analysis: the pitch track gives the start and end pitch and the
   sweep, the level envelope gives the decay.
3. A search renders the synth and compares it with the reference (spectra over time, pitch
   curve, level envelope), adjusting body, click and rumble until it gets as close as it can.

The status bar shows how close it got (**match**, in %). The clone sets the Body, Click and
Rumble panels (rumble off if the reference has no tail), puts To Kick back to neutral and
bypasses the FX chain, since the reference already has its own processing. Samples stay as
they are. **Undo** brings back the kick from before.

The synth cannot copy everything: a sampled top, a layered transient or heavy processing
lower the match. With **+ Attack** on, the reference's own attack (its first few tens of
milliseconds, with the lows cut and a short fade) also goes into a free sample slot and the
synth click goes off: the synth carries the body, the real attack sits on top. Try **Phase
align** on that slot if the low end thins out.

## 2 · Layers: synth + up to 12 samples

**+ Add sample** loads a WAV, FLAC or MP3 into the next free slot (longer files keep their first
3 s). Each row shows the layer on the timeline:

- drag the middle to move it, the left edge to trim its start, the right edge to set its length
  (Shift for fine moves, double-click to put it back at 0 ms);
- **M** / **S** mute and solo (across synth and samples), **L** keeps the layer when
  randomising, **KEY** makes it follow the played note;
- click a row to edit it in the inspector: volume, pitch (varispeed), start, length, low-pass,
  high-pass, drive, width, fade in/out times and curves; Replace or Remove the sample.

The **Synth** row is the Synth tab's output; its **KEY** is the Body panel's Key track.
**Show 12 slots** switches to compact rows with every slot. Under the stack, **Phase align**
nudges each sample layer (±5 ms) to line up with the synth, and **Auto gain** sets the kick's
peak to −1 dBFS.

Samples are saved inside the plugin state (as 32-bit audio), so a project reopens with them
even if the files moved. No samples of your own? The **Library** has 39 factory one-shots
(see below).

**Bounce ↓** (in the layer mix header, or **Bounce to slot** in the Synth tab) renders the
synth layers into the next free slot as a sample named "Synth bounce N". The synth keeps
playing, so you can mute it, keep both, or build a second synth kick on top of the first.

Dragging files from Finder onto the window does not work yet: nih-plug's window backend does not
pass file drops to the editor. Use **+ Add sample** or the Library.

## 3 · FX: effects on the summed kick

Seven modules, each with an on/off switch, a curve of what it does and four knobs:

| Module | Knobs | Curve |
|---|---|---|
| Drive | Drive, Tone (low-pass after it), Mix, Out; oversampling chip (1x–8x, default 2x) in the title | Transfer curve |
| EQ | Low (shelf at 80 Hz), Low-mid (bell), Freq, High (shelf at 8 kHz) | Frequency response |
| Transient | Attack, Sustain, Speed, Mix | Envelope of a test kick before and after |
| Filter | Low cut, Slope (12/24 dB), High cut, Res | Frequency response |
| Glue | Threshold, Ratio, Attack, Release (compressor, soft knee) | Input/output level |
| Clipper | Ceiling, Knee, Oversample (1x–8x), Gain | Waveform before and after |
| Limiter | Gain, Ceiling, Lookahead (0–3 ms), Release | Input/output level |

The chain bar shows the order; click a module there to bypass it. **Oversampling** on the
chain bar sets Drive and Clipper (the modules that distort) to one factor together (1x, 2x,
4x or 8x), or leaves each to its own (**Per module**): more means less aliasing and more CPU.
While it is set, the modules' own oversampling controls are dimmed. Drag a chip, or a card by
its title bar, onto another chip or card to move it to that place; on each card, ‹ › also move
it earlier or later, and × takes it out (its settings stay); **+ Add module** puts it back at
the end. The Limiter is a stereo-linked look-ahead peak limiter: its output never passes the
ceiling, and the look-ahead (like the oversampling) delays the kick slightly, the same in
playback and export. The Output strip compares the kick before (grey) and after (white) the chain, with its
peak and loudness (LUFS, ungated, for a single hit); **Before / After** switches the whole
chain, and **Clip preview** marks in red where the output passes 0 dBFS. Every module starts
bypassed, so a new instance sounds like the Synth and Layers tabs alone.

The chain runs on the audio thread after the voice (so it also shapes the key-followed
layers), and starts from a clean state on each hit from silence, exactly as the export does.
FX knobs act immediately. All seven modules on, with the Clipper at 4x, cost about 1.4 % of one
core at 48 kHz while a kick sounds; the chain stops half a second after the hit ends.

## Presets, A/B, Randomise and Chaos

The header's **‹ name ›** steps through the presets; click the name to open the browser
(categories on the left: Init, Peak Time, Hard, Industrial, Rumble, Minimal, Deep / Dub,
User). A preset is the whole kick: synth layers, sample slots **with their audio**, the FX
chain and the output settings (not the window size). Factory presets use only the synth
layers, so loading one empties the slots.

- **Save** asks for a name and writes a `.kspreset` file (JSON) to the user folder:
  `~/Library/Application Support/Kick Surgeon/Presets` on macOS, `%APPDATA%\Kick Surgeon\Presets`
  on Windows, `~/.local/share/kick-surgeon/presets` on Linux. The same name overwrites. Files
  copied into that folder show up after **Rescan**.
- **A / B**: two sounds to compare. Switching keeps the side you leave; the first switch to
  B copies A.
- **Randomise** makes a new kick from the current one: synth layers (kept in musical
  ranges), FX knobs and switches, and each loaded slot's volume, start and drive (pitch back
  to 0). Layers with **L** (lock) on are kept: the Synth row and each sample slot have one.
  Mutes and solos are never touched; the samples and the chain order only with the options
  below.
- **Style** (the chip after Randomise; click for the next): Any, Peak Time, Hard,
  Industrial, Rumble, Minimal, Deep / Dub. Each narrows the ranges Randomise uses.
- **+ Samples**: Randomise also gives every loaded, unlocked slot a new sample from its own
  library category. A sample comes back only after the rest of its category, never within 5
  rolls.
- **Chaos** (click: Off, Pitch, FX, Both) adds rolls on top of Randomise. *Pitch*: each
  unlocked sample slot -3 to +3 semitones. *FX*: the chain's modules in a new order (a
  Limiter stays last) with new settings. **↻** rolls only what Chaos controls and keeps the
  rest of the kick.

Loading a preset, A/B and Randomise each restore the whole state at once, so the host sees
one change (its undo and automation follow).

**Undo / redo** (⌘Z / ⇧⌘Z, Ctrl+Z / Ctrl+Y, or the buttons in the bottom bar) steps the whole
kick back and forward: every parameter and the loaded samples, including Randomise, presets,
A/B, sample loads and bounces. Changes within 0.4 s make one step; 100 steps are kept for as
long as the plugin is loaded (closing the window keeps them; they are not saved in the
project).

## Sample library

**Library** in the Layers tab opens the panel in place of the inspector:

- **Factory**: 39 one-shots in five categories (Kicks, Clicks & Tops, Bodies & Subs,
  Rumbles, Noise & Texture). They are not files: each is a recipe for Kick Surgeon's own synth,
  rendered when you preview or load it, so they are original (same licence as the code).
- **My samples**: WAV, FLAC and MP3 files in `~/Library/Application Support/Kick Surgeon/Samples`
  (macOS; next to the presets folder elsewhere), plus folders added with **Add folder…**.
  A file's category is the subfolder it is in. **Rescan** after adding files.
- **★**: favourites (☆ on an item). Favourites and added folders are kept in `library.json`
  in the same Kick Surgeon folder.

Search matches names and categories. **▶** previews an item (once, without the FX chain;
click again to stop). Drag an item onto a slot row to load it there (replacing what it
held), or **+** loads it into the next free slot. **RND** on a slot row loads another sample
from the same library category and keeps the slot's settings.

## Export and drag to the DAW

Everything is in the bottom bar. The file is the kick exactly as it plays: synth, samples,
the FX chain and the Output gain, as a **24-bit WAV** at the session's sample rate, trimmed so
it starts on the transient (no latency gap).

- **Drag to DAW** (macOS): press on it and drag onto a track, a Drum Rack pad, a sampler or
  the desktop.
- **Export…** asks where to save.
- **Reveal** shows the last export in Finder / Explorer.

Dragged files are written to the **Exports** folder (see [Where your files
live](../README.md#where-your-files-live)), named after the preset with a short fingerprint
of the sound, so the same kick is never written twice and a different one never overwrites
it.

## Keyboard and mouse

| Key / gesture | Does |
|---|---|
| Space | Hit (plays the kick) |
| ⌘Z / Ctrl+Z | Undo |
| ⇧⌘Z / Ctrl+Shift+Z / Ctrl+Y | Redo |
| Drag a knob up/down | Change it (Shift: fine) |
| Double-click a knob | Back to its default |
| Scroll on a knob | Nudge |
| Click the display | Hit |
| Click the Synth row (Layers tab) | Opens the Synth tab |

## Parameters

Render parameters change the kick from the **next hit** on (a full kick renders in 5–16 ms).
Key Follow, FX, Velocity and Output act immediately. Each layer also has On, Mute and Solo.

| Section | Parameter | Range | What it does |
|---|---|---|---|
| Click | Source | Noise / Blip | Filtered noise burst or a sine blip |
| | Tone | 0.5–12 kHz | Noise low-pass, or blip frequency |
| | Decay | 1–100 ms | Length of the click |
| | Level | −40 to +6 dB | Peak level of the click (also the Click fader) |
| | Offset | −10 to +10 ms | Click timing against the body (negative: click first) |
| | HP | 20–5000 Hz | High-pass on the click |
| | Width | 0–100 % | Stereo spread of the noise click |
| Body | Wave | Sine / Tri | Oscillator shape |
| | Start Pitch | 40–2000 Hz | Pitch at the start of the hit |
| | End Pitch | 20–200 Hz | Pitch the kick settles on (its fundamental) |
| | Sweep | 1–300 ms | How fast the pitch falls |
| | Curve | 0–100 % | Shape of the pitch drop (50 % = exponential, higher = rounder) |
| | Decay | 20–2000 ms | Length of the body |
| | Drive | 0–100 % | Tanh saturation |
| | Level | −40 to +6 dB | Body fader |
| | Key track | on/off | The synth layers follow the played note (root = End Pitch) |
| | Tune Snap | on/off | Keep End Pitch on the nearest semitone |
| Rumble | Space | Room / Hall / Plate | Reverb character |
| | Send | 0–100 % | How much body feeds the reverb |
| | Decay | 0.2–6 s | Reverb time |
| | Drive | 0–100 % | Saturation after the reverb |
| | Low-pass | 40–1000 Hz | 24 dB/oct low-pass on the tail |
| | Duck | 0–100 % | How far the tail is pushed down under the body |
| | Release | 10–1000 ms | How fast the ducking lets go |
| | Level | −40 to +6 dB | Rumble fader |
| To Kick | Level | −40 to +6 dB | Level of the summed synth layers |
| | Tilt | ±6 dB | Tilt EQ around 1 kHz |
| | Low cut | Off–300 Hz | 12 dB/oct high-pass |
| | Width | Mono–200 % | Stereo width (Mono by default) |
| | Mode | As 1 layer / Per layer | How the layers join the Layers tab (Per layer rows are not built yet) |
| Layers tab | Synth Mute / Solo | on/off | The Synth row in the stack |
| | Auto Gain | on/off | Normalise the kick's peak to −1 dBFS (default on) |
| Slot 01–12 | Start | 0–1000 ms | Position on the timeline |
| | Trim | 0–2000 ms | How far into the sample playback starts |
| | Length | 5–3000 ms | How long the layer lasts |
| | Fade In / Out | 0–500 / 0–1000 ms | With Lin, Exp, S or Log curves |
| | Volume | −40 to +12 dB | Layer level |
| | Pitch | ±24 st | Varispeed (also changes length) |
| | Low-pass / High-pass | Off–20 kHz / Off–2 kHz | 12 dB/oct filters |
| | Drive, Width | 0–100 %, Mono–200 % | Saturation and stereo width |
| | Mute, Solo, Key Follow, Lock | on/off | Row buttons |
| FX | FX (Before/After) | on/off | The whole chain |
| | Oversampling | Per module, 1x–8x | One factor for Drive and Clipper, or each its own |
| | Place 1–7 | Empty or a module | Chain order |
| | Drive: Drive, Tone, Mix, Out, Oversample | 0–100 %, 200 Hz–20 kHz, 0–100 %, ±12 dB, 1x–8x | Saturation |
| | EQ: Low, Low-mid, Freq, High | ±12 dB, ±12 dB, 100 Hz–2 kHz, ±12 dB | Shelves and a bell |
| | Transient: Attack, Sustain, Speed, Mix | ±12 dB, ±12 dB, 1–50 ms, 0–100 % | Attack and body shaping |
| | Filter: Low cut, Slope, High cut, Res | Off–500 Hz, 12/24 dB, 1 kHz–Off, 0.5–4 | High-pass and low-pass |
| | Glue: Threshold, Ratio, Attack, Release | −40–0 dB, 1–20:1, 0.1–100 ms, 10–1000 ms | Compressor |
| | Clipper: Ceiling, Knee, Oversample, Gain | −12–0 dB, 0–100 %, 1x–8x, 0–24 dB | Soft or hard clip |
| | Limiter: Gain, Ceiling, Lookahead, Release | 0–24 dB, −12–0 dB, 0–3 ms, 5–500 ms | Peak limiter |
| Output | Velocity | 0–100 % | How much note velocity changes the level |
| | Output | −30 to +6 dB | Output gain |

## kick-render: kicks to WAV from the command line

```sh
cargo run -p kick-render --release -- --out loop.wav --bpm 130 --bars 2 && afplay loop.wav
cargo run -p kick-render --release -- --start 300 --end 50 --sweep 40 --decay 400 --drive 0.6 --out kick.wav
cargo run -p kick-render --release -- --no-rumble --click-level -12 --out dry.wav
cargo run -p kick-render --release -- --sample punch.wav --sample sub.wav --auto-gain --out stack.wav
cargo run -p kick-render --release -- --fx-drive 0.5 --fx-glue -20 --fx-clip 6 --fx-limit 3 --out hot.wav
cargo run -p kick-render --release -- --clone reference.wav --out clone.wav    # prints the fit
cargo run -p kick-render --release -- --help
```
