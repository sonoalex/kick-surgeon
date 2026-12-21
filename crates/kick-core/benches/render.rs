//! Render-time and playback benchmarks. `cargo bench -p kick-core`
//! Budget (PLAN.md): a full kick renders in well under 50 ms.

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use kick_core::{
    render_kick, render_kick_parts, FxChain, FxSettings, KickPatch, KickVoice, Sample,
};

/// A 0.6 s stereo test sample (decaying sine), as a loaded file would be.
fn test_sample() -> Sample {
    let sr = 44_100.0;
    let n = (0.6 * sr) as usize;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            (std::f32::consts::TAU * 55.0 * t).sin() * (-t / 0.2).exp()
        })
        .collect();
    Sample::new("bench", sr, x.clone(), x)
}

fn render(c: &mut Criterion) {
    let full_stack = {
        let mut p = KickPatch::default();
        let sample: kick_core::SampleRef = test_sample().into();
        for (i, slot) in p.slots.iter_mut().enumerate() {
            slot.sample = Some(sample.clone());
            slot.settings.pitch_st = i as f32 * 0.5;
            slot.settings.lowpass_hz = 4000.0;
            slot.settings.key_follow = i % 2 == 0;
        }
        p.auto_gain = true;
        p
    };
    let cases = [
        ("synth layers (default)", KickPatch::default()),
        ("synth + 12 sample slots", full_stack),
    ];
    for (name, patch) in cases {
        for sr in [48_000.0, 96_000.0] {
            c.bench_function(&format!("render {name} @ {} kHz", sr / 1000.0), |b| {
                b.iter(|| render_kick_parts(black_box(&patch), sr))
            });
        }
    }
}

fn playback(c: &mut Criterion) {
    let sr = 48_000.0;
    let mut patch = KickPatch::default();
    patch.slots[0].sample = Some(test_sample().into());
    patch.slots[0].settings.key_follow = true;
    let parts = render_kick_parts(&patch, sr);
    let kick = parts.as_parts();
    let mut voice = KickVoice::new(sr);
    for (name, rate) in [("rate 1", 1.0), ("key follow", 1.37)] {
        c.bench_function(&format!("play 512 samples, {name}"), |b| {
            b.iter(|| {
                voice.trigger(kick, rate, 1.0);
                let mut acc = 0.0;
                for _ in 0..512 {
                    acc += voice.next_sample(kick).0;
                }
                black_box(acc)
            })
        });
    }
}

fn fx(c: &mut Criterion) {
    let sr = 48_000.0;
    let kick = render_kick(&KickPatch::default(), sr);
    let (l, r) = (&kick.left[..512], &kick.right[..512]);
    for (name, os) in [("all modules, clip 4x", 4), ("all modules, clip 8x", 8)] {
        let mut s = FxSettings::default();
        for m in kick_core::Module::ALL {
            s.set_module_on(m, true);
        }
        s.clip.oversample = os;
        let mut chain = FxChain::new(sr);
        chain.configure(&s);
        c.bench_function(&format!("fx 512 samples, {name}"), |b| {
            b.iter(|| {
                let mut acc = 0.0;
                for (&a, &b) in l.iter().zip(r) {
                    acc += chain.process(a, b).0;
                }
                black_box(acc)
            })
        });
    }
}

fn fx_each(c: &mut Criterion) {
    let sr = 48_000.0;
    let kick = render_kick(&KickPatch::default(), sr);
    let (l, r) = (&kick.left[..512], &kick.right[..512]);
    for m in kick_core::Module::ALL {
        let mut s = FxSettings::default();
        s.set_module_on(m, true);
        let mut chain = FxChain::new(sr);
        chain.configure(&s);
        c.bench_function(&format!("fxeach {}", m.name()), |b| {
            b.iter(|| {
                let mut acc = 0.0;
                for (&a, &b) in l.iter().zip(r) {
                    acc += chain.process(a, b).0;
                }
                black_box(acc)
            })
        });
    }
}

criterion_group!(benches, render, playback, fx, fx_each);
criterion_main!(benches);
