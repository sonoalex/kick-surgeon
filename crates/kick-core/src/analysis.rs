//! Analysis for the editor's display: the spectrum of a one-shot on a log-frequency axis and
//! its level over time. Not used on the audio thread.

/// Longest FFT (2^17: 2.7 s at 48 kHz). Longer input is cut.
const MAX_FFT: usize = 1 << 17;

/// In-place radix-2 complex FFT. `re.len()` must be a power of two equal to `im.len()`.
pub fn fft(re: &mut [f32], im: &mut [f32]) {
    fft_with(re, im, &twiddles(re.len()));
}

/// The twiddle factors [`fft_with`] needs for size `n`: worth keeping when running many FFTs
/// of one size.
pub fn twiddles(n: usize) -> Vec<(f32, f32)> {
    (0..n / 2)
        .map(|k| {
            let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
            (a.cos() as f32, a.sin() as f32)
        })
        .collect()
}

/// [`fft`] with precomputed [`twiddles`] for this size.
pub fn fft_with(re: &mut [f32], im: &mut [f32], twiddles: &[(f32, f32)]) {
    let n = re.len();
    assert!(n.is_power_of_two() && im.len() == n && twiddles.len() == n / 2);
    // Bit-reversal permutation.
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    // Stage `len` uses every `n / len`-th twiddle.
    let mut len = 2;
    while len <= n {
        let stride = n / len;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (w_re, w_im) = twiddles[k * stride];
                let (a, b) = (start + k, start + k + len / 2);
                let t_re = re[b] * w_re - im[b] * w_im;
                let t_im = re[b] * w_im + im[b] * w_re;
                re[b] = re[a] - t_re;
                im[b] = im[a] - t_im;
                re[a] += t_re;
                im[a] += t_im;
            }
        }
        len *= 2;
    }
}

/// Magnitude spectrum of a one-shot (zero-padded to a power of two, no window: a decaying
/// kick ends near zero anyway). Returns `n / 2 + 1` bins and the FFT size `n`.
pub fn magnitude_spectrum(x: &[f32]) -> (Vec<f32>, usize) {
    let n = x.len().clamp(2, MAX_FFT).next_power_of_two();
    let mut re = vec![0.0; n];
    let len = x.len().min(n);
    re[..len].copy_from_slice(&x[..len]);
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let mag = (0..=n / 2).map(|k| re[k].hypot(im[k])).collect();
    (mag, n)
}

/// Frequency of point `i` of `points` spaced evenly in log frequency from `f_min` to `f_max`.
pub fn log_frequency(i: usize, points: usize, f_min: f32, f_max: f32) -> f32 {
    let t = i as f32 / (points.max(2) - 1) as f32;
    f_min * (f_max / f_min).powf(t)
}

/// The spectrum at `points` log-spaced frequencies, in dB (20 log10 of the magnitude), each
/// the RMS of the bins within `smoothing` octaves around it (at least the nearest bin).
pub fn log_spectrum_db(
    x: &[f32],
    sample_rate: f32,
    f_min: f32,
    f_max: f32,
    points: usize,
    smoothing: f32,
) -> Vec<f32> {
    let (mag, n) = magnitude_spectrum(x);
    let hz_per_bin = sample_rate / n as f32;
    let half_band = 2f32.powf(smoothing / 2.0);
    (0..points)
        .map(|i| {
            let f = log_frequency(i, points, f_min, f_max);
            let lo = ((f / half_band / hz_per_bin).floor() as usize).min(mag.len() - 1);
            let hi = ((f * half_band / hz_per_bin).ceil() as usize).clamp(lo + 1, mag.len());
            let power = mag[lo..hi].iter().map(|m| m * m).sum::<f32>() / (hi - lo) as f32;
            10.0 * power.max(1e-20).log10()
        })
        .collect()
}

/// Spectrum analyser: a Hann-windowed FFT of `x` (its length a power of two) at `points`
/// log-spaced frequencies, each the loudest bin within `smoothing` octaves around it, in
/// dBFS (a full-scale sine reads about 0 dB).
pub fn analyser_dbfs(
    x: &[f32],
    sample_rate: f32,
    f_min: f32,
    f_max: f32,
    points: usize,
    smoothing: f32,
) -> Vec<f32> {
    let n = x.len();
    assert!(n.is_power_of_two() && n >= 2);
    let mut re: Vec<f32> = x
        .iter()
        .enumerate()
        .map(|(i, v)| v * 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / n as f32).cos()))
        .collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    // A sine of amplitude A peaks at A * n / 4 through the Hann window.
    let scale = 4.0 / n as f32;
    let mag: Vec<f32> = (0..=n / 2).map(|k| re[k].hypot(im[k]) * scale).collect();
    let hz_per_bin = sample_rate / n as f32;
    let half_band = 2f32.powf(smoothing / 2.0);
    (0..points)
        .map(|i| {
            let f = log_frequency(i, points, f_min, f_max);
            let lo = ((f / half_band / hz_per_bin).round() as usize).min(mag.len() - 1);
            let hi = ((f * half_band / hz_per_bin).round() as usize).clamp(lo + 1, mag.len());
            let peak = mag[lo..hi].iter().copied().fold(0.0f32, f32::max);
            20.0 * peak.max(1e-10).log10()
        })
        .collect()
}

/// Peak level of each of `columns` equal slices of `x`, in dBFS.
pub fn peak_envelope_db(x: &[f32], columns: usize) -> Vec<f32> {
    let columns = columns.max(1);
    (0..columns)
        .map(|c| {
            let i0 = c * x.len() / columns;
            let i1 = ((c + 1) * x.len() / columns).max(i0 + 1).min(x.len());
            let peak = x
                .get(i0..i1)
                .unwrap_or(&[])
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()));
            20.0 * peak.max(1e-10).log10()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const SR: f32 = 48_000.0;

    fn sine(hz: f32, len: usize, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| (2.0 * PI * hz * i as f32 / SR).sin() * amp)
            .collect()
    }

    #[test]
    fn fft_matches_a_direct_dft() {
        let x: Vec<f32> = (0..64)
            .map(|i| ((i * 7919) % 97) as f32 / 97.0 - 0.5)
            .collect();
        let (mut re, mut im) = (x.clone(), vec![0.0; 64]);
        fft(&mut re, &mut im);
        for k in 0..64 {
            let (mut dr, mut di) = (0.0f64, 0.0f64);
            for (t, &v) in x.iter().enumerate() {
                let a = -2.0 * std::f64::consts::PI * (k * t) as f64 / 64.0;
                dr += v as f64 * a.cos();
                di += v as f64 * a.sin();
            }
            assert!((re[k] as f64 - dr).abs() < 1e-4 && (im[k] as f64 - di).abs() < 1e-4);
        }
    }

    #[test]
    fn a_sine_peaks_at_its_frequency() {
        for hz in [45.0, 110.0, 1_000.0, 6_000.0] {
            let db = log_spectrum_db(&sine(hz, 24_000, 0.5), SR, 16.0, 16_000.0, 400, 1.0 / 12.0);
            let top = (0..db.len())
                .max_by(|&a, &b| db[a].total_cmp(&db[b]))
                .unwrap();
            let f = log_frequency(top, 400, 16.0, 16_000.0);
            // Within the smoothing band (the bins are 1.5 Hz apart: a plateau at 45 Hz).
            assert!((f / hz).log2().abs() < 1.0 / 12.0, "{hz} Hz peaked at {f}");
            // An octave away it is far down.
            let away = (((hz * 2.0 / 16.0).ln() / (1000f32).ln()) * 399.0).round() as usize;
            if away < db.len() {
                assert!(
                    db[top] - db[away] > 30.0,
                    "{hz}: {} vs {}",
                    db[top],
                    db[away]
                );
            }
        }
    }

    #[test]
    fn a_kick_has_most_energy_near_its_body_pitch() {
        let patch = crate::KickPatch::default();
        let kick = crate::render_kick(&patch, SR).mid();
        let db = log_spectrum_db(&kick, SR, 16.0, 16_000.0, 300, 1.0 / 6.0);
        let top = (0..db.len())
            .max_by(|&a, &b| db[a].total_cmp(&db[b]))
            .unwrap();
        let f = log_frequency(top, 300, 16.0, 16_000.0);
        // The body glides down to `end_hz` and rings there: the peak is within an octave.
        assert!((f / patch.body.end_hz).log2().abs() < 1.0, "peak at {f} Hz");
        assert!(db[top] - db[299] > 40.0, "16 kHz is far down");
    }

    #[test]
    fn analyser_reads_a_full_scale_sine_at_0_dbfs() {
        for hz in [60.0, 1_000.0, 5_000.0] {
            let db = analyser_dbfs(&sine(hz, 8192, 1.0), SR, 16.0, 16_000.0, 300, 1.0 / 6.0);
            let top = db.iter().copied().fold(f32::MIN, f32::max);
            // Hann scalloping loses at most 1.5 dB between bins.
            assert!((-1.6..=0.1).contains(&top), "{hz} Hz: {top} dB");
            let half = analyser_dbfs(&sine(hz, 8192, 0.5), SR, 16.0, 16_000.0, 300, 1.0 / 6.0);
            let half_top = half.iter().copied().fold(f32::MIN, f32::max);
            assert!((top - half_top - 6.02).abs() < 0.05);
        }
        let silent = analyser_dbfs(&[0.0; 1024], SR, 16.0, 16_000.0, 10, 0.1);
        assert!(silent.iter().all(|&v| v <= -199.0));
    }

    #[test]
    fn envelope_follows_the_level() {
        let mut x = sine(100.0, 4800, 1.0);
        x.extend(sine(100.0, 4800, 0.1));
        let env = peak_envelope_db(&x, 4);
        assert!(env[0].abs() < 0.1 && env[1].abs() < 0.1);
        assert!((env[2] + 20.0).abs() < 0.1 && (env[3] + 20.0).abs() < 0.1);
        assert_eq!(peak_envelope_db(&[], 3), vec![-200.0; 3]);
    }
}
