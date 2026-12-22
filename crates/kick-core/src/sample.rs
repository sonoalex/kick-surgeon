//! Audio samples for the Kick tab's layers: decoding from files, and the root-pitch estimate
//! shown in the inspector.

use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Longest sample kept, in seconds. Longer files are cut (a kick layer never needs more).
pub const MAX_SAMPLE_SECONDS: f32 = 3.0;

/// A decoded sample at its own sample rate. Mono files have `right == left`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    /// File name, for display.
    pub name: String,
    pub sample_rate: f32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    /// [`Sample::root_hz`], worked out on first use.
    root: OnceLock<Option<f32>>,
}

impl Sample {
    pub fn len(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn seconds(&self) -> f32 {
        self.len() as f32 / self.sample_rate
    }

    pub fn is_stereo(&self) -> bool {
        self.left != self.right
    }

    /// Builds a sample, cutting it at [`MAX_SAMPLE_SECONDS`].
    pub fn new(name: impl Into<String>, sample_rate: f32, left: Vec<f32>, right: Vec<f32>) -> Self {
        let max = (MAX_SAMPLE_SECONDS * sample_rate) as usize;
        let n = left.len().min(right.len()).min(max);
        let (mut left, mut right) = (left, right);
        left.truncate(n);
        right.truncate(n);
        Self {
            name: name.into(),
            sample_rate,
            left,
            right,
            root: OnceLock::new(),
        }
    }

    /// Fundamental of the sample's tail, in Hz (20–500 Hz), if it has a clear one.
    ///
    /// Kicks settle on their fundamental after the transient, so the estimate looks at the
    /// part after the peak: normalised autocorrelation over 50 ms (or what there is).
    pub fn root_hz(&self) -> Option<f32> {
        *self.root.get_or_init(|| self.estimate_root())
    }

    fn estimate_root(&self) -> Option<f32> {
        let mono: Vec<f32> = self
            .left
            .iter()
            .zip(&self.right)
            .map(|(l, r)| (l + r) * 0.5)
            .collect();
        let sr = self.sample_rate;
        let peak = mono
            .iter()
            .enumerate()
            .fold((0, 0.0f32), |(pi, pv), (i, &v)| {
                if v.abs() > pv {
                    (i, v.abs())
                } else {
                    (pi, pv)
                }
            })
            .0;
        // Skip the transient: start 15 ms after the peak.
        let start = peak + (0.015 * sr) as usize;
        let window = (0.05 * sr) as usize;
        let min_lag = (sr / 500.0) as usize;
        let max_lag = (sr / 20.0) as usize;
        if start + window + max_lag > mono.len() {
            return None;
        }
        let x = &mono[start..start + window + max_lag];
        let energy = |a: usize| x[a..a + window].iter().map(|v| v * v).sum::<f32>();
        let e0 = energy(0);
        if e0 < 1e-8 {
            return None;
        }
        let corr = |lag: usize| {
            let c: f32 = (0..window).map(|i| x[i] * x[i + lag]).sum();
            c / (e0 * energy(lag)).sqrt().max(1e-12)
        };
        // First lag where the correlation peaks above 0.8 after having dipped.
        let mut best = None;
        let mut prev = corr(min_lag);
        let mut rising = false;
        for lag in min_lag + 1..=max_lag {
            let c = corr(lag);
            if c > prev {
                rising = true;
            } else if rising && prev > 0.8 {
                best = Some(lag - 1);
                break;
            } else {
                rising = false;
            }
            prev = c;
        }
        let lag = best? as f32;
        Some(sr / lag)
    }
}

/// A shared, immutable sample. Equality is identity, so comparing patches stays cheap.
#[derive(Debug, Clone)]
pub struct SampleRef(pub Arc<Sample>);

impl PartialEq for SampleRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::ops::Deref for SampleRef {
    type Target = Sample;
    fn deref(&self) -> &Sample {
        &self.0
    }
}

impl From<Sample> for SampleRef {
    fn from(s: Sample) -> Self {
        Self(Arc::new(s))
    }
}

/// Decodes an audio file (WAV, FLAC or MP3). Takes the first two channels.
pub fn load_sample(path: &Path) -> Result<Sample, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sample".into());
    let file = std::fs::File::open(path).map_err(|e| format!("{name}: {e}"))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("{name}: not a supported audio file ({e})"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| format!("{name}: no audio track"))?;
    let track_id = track.id;
    let sample_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| format!("{name}: unknown sample rate"))? as f32;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("{name}: {e}"))?;

    let max = (MAX_SAMPLE_SECONDS * sample_rate) as usize;
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while left.len() < max {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("{name}: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let channels = decoded.spec().channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        buf.copy_interleaved_ref(decoded);
        for frame in buf.samples().chunks(channels) {
            left.push(frame[0]);
            right.push(if channels > 1 { frame[1] } else { frame[0] });
        }
    }
    if left.is_empty() {
        return Err(format!("{name}: no audio"));
    }
    Ok(Sample::new(name, sample_rate, left, right))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn kick_like(hz: f32, sr: f32) -> Sample {
        let n = (0.4 * sr) as usize;
        let s: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / sr;
                (TAU * hz * t).sin() * (-t / 0.2).exp()
            })
            .collect();
        Sample::new("test", sr, s.clone(), s)
    }

    #[test]
    fn root_of_a_sine_tail() {
        for hz in [44.0, 55.0, 120.0] {
            let root = kick_like(hz, 48_000.0).root_hz().unwrap();
            assert!((root - hz).abs() / hz < 0.02, "{hz}: {root}");
        }
    }

    #[test]
    fn noise_has_no_root() {
        let mut n = crate::dsp::Noise::new(3);
        let s: Vec<f32> = (0..20_000).map(|_| n.sample()).collect();
        assert_eq!(Sample::new("n", 48_000.0, s.clone(), s).root_hz(), None);
    }

    #[test]
    fn long_files_are_cut() {
        let s = Sample::new("x", 1000.0, vec![0.0; 10_000], vec![0.0; 10_000]);
        assert_eq!(s.len(), 3000);
    }

    #[test]
    fn loads_a_wav() {
        let dir = std::env::temp_dir().join(format!("kick-surgeon-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kick.wav");
        let spec_sr = 44_100;
        let k = kick_like(50.0, spec_sr as f32);
        write_test_wav(&path, spec_sr, &k.left);
        let loaded = load_sample(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(loaded.name, "kick.wav");
        assert_eq!(loaded.sample_rate, 44_100.0);
        assert_eq!(loaded.len(), k.len());
        assert!(!loaded.is_stereo());
        let err = loaded
            .left
            .iter()
            .zip(&k.left)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(err < 1e-4, "{err}");
    }

    #[test]
    fn rejects_non_audio() {
        let path =
            std::env::temp_dir().join(format!("kick-surgeon-not-audio-{}.txt", std::process::id()));
        std::fs::write(&path, "hello").unwrap();
        assert!(load_sample(&path).is_err());
        std::fs::remove_file(&path).ok();
    }

    /// Minimal 16-bit mono WAV writer (avoids a test dependency).
    fn write_test_wav(path: &Path, sr: u32, samples: &[f32]) {
        let data_len = (samples.len() * 2) as u32;
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data_len).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(sr.to_le_bytes());
        b.extend((sr * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(data_len.to_le_bytes());
        for s in samples {
            b.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }
}
