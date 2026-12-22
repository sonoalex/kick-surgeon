# Kick Surgeon

Open-source techno kick builder, written in Rust. Builds as **VST3** and **CLAP**.

> Status: **M5** (presets and sample library). Synth layers (Click, Body, Rumble, To Kick), up to 12 sample layers
> on a timeline, and an effect chain on the summed kick (Drive, EQ, Transient, Filter, Glue,
> Clipper, Limiter). The stereo kick is rendered on a background thread and played back on each MIDI
> note through the chain, so what you hear is exactly what you export. 32 factory presets,
> user presets, A/B and Randomise, and a sample library with 39 factory samples. Drag the
> kick out of the window into your DAW as a 24-bit WAV (macOS), or use Export… and Reveal.
> See [PLAN.md](PLAN.md).

## Build

```sh
cargo test --workspace                      # engine, render-thread and editor tests
cargo bench -p kick-core                    # render and playback timings
cargo xtask bundle kick_plugin --release    # -> target/bundled/Kick Surgeon.{vst3,clap}
```

## Standalone app (UI + sound, no DAW)

```sh
cargo run -p kick_plugin --bin kick-surgeon --release
```

Opens the Kick Surgeon window and plays through the default audio output. Press **Hit** for one
kick (or click the waveform), or **Loop 128 BPM** for a four-on-the-floor loop, and turn the
knobs while it plays.
A MIDI keyboard also works (`--midi-input`, see `--help`). Knobs: drag up/down, Shift for fine
control, double-click to reset, scroll to nudge.

## Layers tab (2): synth + sample layers

**+ Add sample** loads a WAV, FLAC or MP3 into the next free slot (longer files keep their first
3 s). Each row shows the layer on the timeline:

- drag the middle to move it, the left edge to trim its start, the right edge to set its length
  (Shift for fine moves, double-click to put it back at 0 ms);
- **M** / **S** mute and solo (across synth and samples), **L** keeps the layer when
  randomising (M5), **KEY** makes it follow the played note;
- click a row to edit it in the inspector: volume, pitch (varispeed), start, length, low-pass,
  high-pass, drive, width, fade in/out times and curves; Replace or Remove the sample.

The **Synth** row is the Synth tab's output; its **KEY** is the Body panel's Key track.
**Show 12 slots** switches to compact rows with every slot. Under the stack, **Phase align**
nudges each sample layer (±5 ms) to line up with the synth, and **Auto gain** sets the kick's
peak to −1 dBFS.

Samples are saved inside the plugin state (as 32-bit audio), so a project reopens with them
even if the files moved. To try it without your own samples:

```sh
target/release/kick-render --out demo-samples/punch.wav --start 900 --end 95 --sweep 12 --decay 60 --drive 0.7 --no-rumble --no-click --gain 0 --auto-gain
```

Dragging files from Finder onto the window does not work yet: nih-plug's window backend does not
pass file drops to the editor.

## FX tab: effects on the summed kick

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

The chain bar shows the order; click a module there to bypass it. Drag a chip, or a card by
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

## Presets, A/B and Randomise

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

## Listen without a DAW (render to WAV)

```sh
cargo run -p kick-render --release -- --out loop.wav --bpm 130 --bars 2 && afplay loop.wav
cargo run -p kick-render --release -- --start 300 --end 50 --sweep 40 --decay 400 --drive 0.6 --out kick.wav
cargo run -p kick-render --release -- --no-rumble --click-level -12 --out dry.wav
cargo run -p kick-render --release -- --sample punch.wav --sample sub.wav --auto-gain --out stack.wav
cargo run -p kick-render --release -- --fx-drive 0.5 --fx-glue -20 --fx-clip 6 --fx-limit 3 --out hot.wav
cargo run -p kick-render --release -- --help
```

## Try it in Ableton Live (macOS)

```sh
./scripts/install-mac.sh
```

1. In Live, open **Settings → Plug-Ins**, turn on **Use VST3 Plug-In System Folders** and click **Rescan**.
2. In the browser, open **Plug-Ins → VST3 → Kick Surgeon** and drag **Kick Surgeon** onto a MIDI track
   (or onto a Drum Rack pad).
3. Play any note. Every note-on restarts the kick.
4. Click the device's **wrench / Configure** button to see and automate the parameters.

## Parameters

Render parameters change the kick from the **next hit** on (a full kick renders in 5–16 ms).
Key Follow, FX, Velocity and Output act immediately. Each layer also has On, Mute and Solo.

| Section | Parameter | Range | What it does |
|---|---|---|---|
| Click | Source | Noise / Blip | Filtered noise burst or a sine blip (Sample: M3) |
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
| | Mode | As 1 layer / Per layer | How the layers join the Layers tab (Per layer rows: later) |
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

## Validate

The validators are downloaded into `tools/` (git-ignored):
[clap-validator](https://github.com/free-audio/clap-validator/releases) and
[pluginval](https://github.com/Tracktion/pluginval/releases).

```sh
./scripts/validate.sh
```

See [KNOWN_ISSUES.md](KNOWN_ISSUES.md) for the four CLAP tests that are excluded for now.

## Layout

```
crates/kick-core     sound engine: layers, renderer, playback voice (pure DSP, unit-tested)
crates/kick-plugin   nih-plug wrapper: parameters, render thread, MIDI, editor, CLAP/VST3
crates/kick-render   CLI: render kicks and loops to WAV
xtask/               bundler (cargo xtask bundle)
scripts/             install and validation helpers
```

## License

GPL-3.0-or-later (required by nih-plug's VST3 bindings).
