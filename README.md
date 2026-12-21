# Kickforge

Open-source techno kick builder, written in Rust. Builds as **VST3** and **CLAP**.

> Status: **M3** (Kick tab). Synth layers (Click, Body, Rumble, To Kick) plus up to 12 sample
> layers on a timeline, with key follow per layer, phase align and auto gain. The stereo kick
> is rendered on a background thread and played back on each MIDI note, so what you hear is
> exactly what you export. The FX tab, presets and drag-out come next. See [PLAN.md](PLAN.md).

## Build

```sh
cargo test --workspace                      # engine, render-thread and editor tests
cargo bench -p kick-core                    # render and playback timings
cargo xtask bundle kick_plugin --release    # -> target/bundled/Kickforge.{vst3,clap}
```

## Standalone app (UI + sound, no DAW)

```sh
cargo run -p kick_plugin --bin kickforge --release
```

Opens the Kickforge window and plays through the default audio output. Press **Hit** for one
kick (or click the waveform), or **Loop 128 BPM** for a four-on-the-floor loop, and turn the
knobs while it plays.
A MIDI keyboard also works (`--midi-input`, see `--help`). Knobs: drag up/down, Shift for fine
control, double-click to reset, scroll to nudge.

## Kick tab: sample layers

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

## Listen without a DAW (render to WAV)

```sh
cargo run -p kick-render --release -- --out loop.wav --bpm 130 --bars 2 && afplay loop.wav
cargo run -p kick-render --release -- --start 300 --end 50 --sweep 40 --decay 400 --drive 0.6 --out kick.wav
cargo run -p kick-render --release -- --no-rumble --click-level -12 --out dry.wav
cargo run -p kick-render --release -- --sample punch.wav --sample sub.wav --auto-gain --out stack.wav
cargo run -p kick-render --release -- --help
```

## Try it in Ableton Live (macOS)

```sh
./scripts/install-mac.sh
```

1. In Live, open **Settings → Plug-Ins**, turn on **Use VST3 Plug-In System Folders** and click **Rescan**.
2. In the browser, open **Plug-Ins → VST3 → Kickforge** and drag **Kickforge** onto a MIDI track
   (or onto a Drum Rack pad).
3. Play any note. Every note-on restarts the kick.
4. Click the device's **wrench / Configure** button to see and automate the parameters.

## Parameters

Render parameters change the kick from the **next hit** on (a full kick renders in 5–16 ms).
Key Follow, Velocity and Output act immediately. Each layer also has On, Mute and Solo.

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
| | Mode | As 1 layer / Per layer | How the layers join the Kick tab (Per layer rows: later) |
| Kick tab | Synth Mute / Solo | on/off | The Synth row in the stack |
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
