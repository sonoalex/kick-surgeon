//! Renders Kick Surgeon kicks to a WAV file, no DAW needed.
//!
//! ```sh
//! cargo run -p kick-render --release -- --out kick.wav                 # one hit
//! cargo run -p kick-render --release -- --out loop.wav --bpm 130 --bars 2   # four-on-the-floor loop
//! cargo run -p kick-render --release -- --start 300 --end 50 --sweep 40 --decay 400 --drive 0.6
//! cargo run -p kick-render --release -- --no-rumble --click-level -12   # dry kick, quieter click
//! ```
//!
//! Defaults match the plugin's defaults (the Synth tab as in the mockup).

use kick_core::{
    db_to_gain, load_sample, render_kick_parts, FxChain, FxSettings, KickPatch, KickVoice, SLOTS,
};
use std::process::ExitCode;

const USAGE: &str = "\
kick-render: render Kick Surgeon kicks to WAV

Options:
  --out <file>       output WAV (default: kick.wav)
  --sr <hz>          sample rate (default: 48000)
  --start <hz>       start pitch (default: 460)
  --end <hz>         end pitch (default: 45)
  --sweep <ms>       pitch sweep time (default: 28)
  --decay <ms>       decay time (default: 220)
  --drive <0..1>     drive amount (default: 0.3)
  --click-level <db> click layer level (default: -6)
  --rumble-level <db> rumble layer level (default: -9.5)
  --rumble-send <0..1> rumble send (default: 0.42)
  --rumble-decay <s> rumble reverb time (default: 1.8)
  --clone <file>     set the synth to sound like this kick (WAV/FLAC/MP3); prints the result
  --sample <file>    add a WAV/FLAC/MP3 to the stack at 0 ms (repeat for more, up to 12)
  --auto-gain        normalise the kick's peak to -1 dBFS
  --fx-drive <0..1>  FX tab: Drive module on, with this amount
  --fx-glue <db>     FX tab: Glue (compressor) on, with this threshold
  --fx-clip <db>     FX tab: Clipper on, with this input gain (ceiling -0.3 dB)
  --fx-limit <db>    FX tab: Limiter on, with this input gain (ceiling -0.3 dB)
  --no-click         mute the click layer
  --no-rumble        mute the rumble layer
  --gain <db>        output gain (default: -3)
  --bpm <bpm>        render a four-on-the-floor loop at this tempo
  --bars <n>         loop length in 4/4 bars (default: 2, needs --bpm)
  -h, --help         show this help";

struct Options {
    out: String,
    sample_rate: u32,
    patch: KickPatch,
    fx: FxSettings,
    gain_db: f32,
    bpm: Option<f32>,
    bars: u32,
}

fn parse() -> Result<Options, String> {
    let mut o = Options {
        out: "kick.wav".into(),
        sample_rate: 48_000,
        patch: KickPatch::default(),
        fx: FxSettings::default(),
        gain_db: -3.0,
        bpm: None,
        bars: 2,
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        if flag == "-h" || flag == "--help" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        match flag.as_str() {
            "--no-click" => {
                o.patch.mix.click.mute = true;
                continue;
            }
            "--no-rumble" => {
                o.patch.mix.rumble.mute = true;
                continue;
            }
            "--auto-gain" => {
                o.patch.auto_gain = true;
                continue;
            }
            _ => {}
        }
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let num = || {
            value
                .parse::<f32>()
                .map_err(|_| format!("{flag}: '{value}' is not a number"))
        };
        match flag.as_str() {
            "--out" => o.out = value.clone(),
            "--sr" => o.sample_rate = num()? as u32,
            "--start" => o.patch.body.start_hz = num()?,
            "--end" => o.patch.body.end_hz = num()?,
            "--sweep" => o.patch.body.sweep_s = num()? / 1000.0,
            "--decay" => o.patch.body.decay_s = num()? / 1000.0,
            "--drive" => o.patch.body.drive = num()?.clamp(0.0, 1.0),
            "--click-level" => o.patch.mix.click.level = db_to_gain(num()?),
            "--rumble-level" => o.patch.mix.rumble.level = db_to_gain(num()?),
            "--rumble-send" => o.patch.rumble.send = num()?.clamp(0.0, 1.0),
            "--rumble-decay" => o.patch.rumble.decay_s = num()?.max(0.05),
            "--gain" => o.gain_db = num()?,
            "--fx-drive" => {
                o.fx.drive.on = true;
                o.fx.drive.drive = num()?.clamp(0.0, 1.0);
            }
            "--fx-glue" => {
                o.fx.glue.on = true;
                o.fx.glue.threshold_db = num()?;
            }
            "--fx-clip" => {
                o.fx.clip.on = true;
                o.fx.clip.gain_db = num()?;
            }
            "--fx-limit" => {
                o.fx.limit.on = true;
                o.fx.limit.gain_db = num()?;
            }
            "--clone" => {
                let reference = load_sample(std::path::Path::new(&value))?;
                let started = std::time::Instant::now();
                let evals = std::env::var("KS_CLONE_EVALS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(kick_core::fit::DEFAULT_EVALS);
                let c = kick_core::fit::clone_kick_with(&reference, evals)?;
                c.apply_to(&mut o.patch);
                let b = &c.body;
                println!(
                    "Cloned {value} in {:.2} s: match {:.0} %\n  body: {:?} {:.0} -> {:.1} Hz, sweep {:.1} ms, curve {:.2}, decay {:.0} ms, drive {:.2}\n  click: {:.1} dB, tone {:.0} Hz, decay {:.1} ms, HP {:.0} Hz, offset {:+.1} ms",
                    started.elapsed().as_secs_f32(),
                    c.score * 100.0,
                    b.wave,
                    b.start_hz,
                    b.end_hz,
                    b.sweep_s * 1000.0,
                    b.curve,
                    b.decay_s * 1000.0,
                    b.drive,
                    20.0 * c.click_level.log10(),
                    c.click.tone_hz,
                    c.click.decay_s * 1000.0,
                    c.click.hp_hz,
                    c.click.offset_s * 1000.0,
                );
                match c.rumble_level {
                    Some(g) => println!(
                        "  rumble: {:.1} dB, decay {:.2} s, low-pass {:.0} Hz",
                        20.0 * g.log10(),
                        c.rumble.decay_s,
                        c.rumble.lowpass_hz
                    ),
                    None => println!("  rumble: off"),
                }
            }
            "--sample" => {
                let slot = o.patch.used_slots();
                if slot >= SLOTS {
                    return Err(format!("at most {SLOTS} samples"));
                }
                let sample = load_sample(std::path::Path::new(&value))?;
                o.patch.slots[slot].settings.length_s = sample.seconds();
                o.patch.slots[slot].sample = Some(sample.into());
            }
            "--bpm" => o.bpm = Some(num()?),
            "--bars" => o.bars = num()? as u32,
            _ => return Err(format!("unknown option {flag}\n\n{USAGE}")),
        }
    }
    if o.sample_rate < 8_000 {
        return Err("--sr must be at least 8000".into());
    }
    Ok(o)
}

/// Same path as the plugin: render the kick buffer once, then play it with a `KickVoice`
/// on every hit, through the FX chain (reset when a hit starts from silence).
fn render(o: &Options) -> Vec<(f32, f32)> {
    let sr = o.sample_rate as f32;
    let rendered = render_kick_parts(&o.patch, sr);
    let kick = rendered.as_parts();
    let gain = db_to_gain(o.gain_db);

    // Hit times in samples, and the total length.
    let (hits, len): (Vec<usize>, usize) = match o.bpm {
        Some(bpm) => {
            let beat = (60.0 / bpm * sr) as usize;
            let beats = 4 * o.bars.max(1) as usize;
            ((0..beats).map(|b| b * beat).collect(), beats * beat)
        }
        None => (vec![0], kick.len()),
    };

    let mut voice = KickVoice::new(sr);
    let mut fx = FxChain::new(sr);
    fx.configure(&o.fx);
    let mut out = vec![(0.0, 0.0); len];
    let mut next_hit = hits.iter().peekable();
    for (i, s) in out.iter_mut().enumerate() {
        if next_hit.peek().is_some_and(|&&h| h == i) {
            if !voice.is_active() {
                fx.reset();
            }
            voice.trigger(kick, 1.0, 1.0);
            next_hit.next();
        }
        let (l, r) = voice.next_sample(kick);
        let (l, r) = fx.process(l, r);
        *s = (l * gain, r * gain);
    }
    out
}

fn write_wav(path: &str, sample_rate: u32, samples: &[(f32, f32)]) -> Result<(), hound::Error> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    let max = ((1 << 23) - 1) as f32;
    for &(l, r) in samples {
        writer.write_sample((l.clamp(-1.0, 1.0) * max) as i32)?;
        writer.write_sample((r.clamp(-1.0, 1.0) * max) as i32)?;
    }
    writer.finalize()
}

fn main() -> ExitCode {
    let o = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let samples = render(&o);
    let peak = samples
        .iter()
        .fold(0.0f32, |m, &(l, r)| m.max(l.abs()).max(r.abs()));
    if let Err(e) = write_wav(&o.out, o.sample_rate, &samples) {
        eprintln!("could not write {}: {e}", o.out);
        return ExitCode::FAILURE;
    }
    println!(
        "Wrote {} ({:.2} s, {} Hz, peak {:.1} dBFS)",
        o.out,
        samples.len() as f32 / o.sample_rate as f32,
        o.sample_rate,
        20.0 * peak.max(1e-9).log10()
    );
    ExitCode::SUCCESS
}
