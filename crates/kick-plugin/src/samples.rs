//! The audio loaded into the Kick tab's 12 slots, saved inside the plugin state so a project
//! reopens with its samples even if the files have moved.
//!
//! Stored per slot: file name, sample rate, channel count and the audio as base64-encoded
//! 32-bit floats (interleaved for stereo). A 1 s stereo kick at 48 kHz is about 512 KB.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use kick_core::{Sample, SampleRef, SLOTS};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Default)]
pub struct SampleBank {
    pub slots: [Option<SampleRef>; SLOTS],
}

impl SampleBank {
    pub fn used(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    /// First empty slot, if any.
    pub fn first_free(&self) -> Option<usize> {
        self.slots.iter().position(|s| s.is_none())
    }
}

#[derive(Serialize, Deserialize)]
struct StoredSample {
    name: String,
    sample_rate: f32,
    channels: u8,
    /// base64 of little-endian f32 samples, interleaved when stereo.
    data: String,
}

impl From<&Sample> for StoredSample {
    fn from(s: &Sample) -> Self {
        let stereo = s.is_stereo();
        let mut bytes = Vec::with_capacity(s.len() * 4 * if stereo { 2 } else { 1 });
        for i in 0..s.len() {
            bytes.extend_from_slice(&s.left[i].to_le_bytes());
            if stereo {
                bytes.extend_from_slice(&s.right[i].to_le_bytes());
            }
        }
        Self {
            name: s.name.clone(),
            sample_rate: s.sample_rate,
            channels: if stereo { 2 } else { 1 },
            data: B64.encode(bytes),
        }
    }
}

impl StoredSample {
    fn decode(&self) -> Option<Sample> {
        let bytes = B64.decode(&self.data).ok()?;
        if !(1..=2).contains(&self.channels)
            || !(1000.0..=768_000.0).contains(&self.sample_rate)
            || bytes.len() % (4 * self.channels as usize) != 0
        {
            return None;
        }
        let values: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .map(|v| if v.is_finite() { v } else { 0.0 })
            .collect();
        let (left, right) = if self.channels == 2 {
            (
                values.iter().step_by(2).copied().collect(),
                values.iter().skip(1).step_by(2).copied().collect(),
            )
        } else {
            (values.clone(), values)
        };
        Some(Sample::new(
            self.name.clone(),
            self.sample_rate,
            left,
            right,
        ))
    }
}

impl Serialize for SampleBank {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let stored: Vec<Option<StoredSample>> = self
            .slots
            .iter()
            .map(|s| s.as_ref().map(|s| StoredSample::from(&**s)))
            .collect();
        stored.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SampleBank {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored: Vec<Option<StoredSample>> = Vec::deserialize(deserializer)?;
        let mut bank = SampleBank::default();
        // Unreadable entries load as empty slots rather than failing the whole state.
        for (slot, s) in bank.slots.iter_mut().zip(stored) {
            *slot = s.and_then(|s| s.decode()).map(SampleRef::from);
        }
        Ok(bank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_mono_and_stereo() {
        let mut bank = SampleBank::default();
        let mono: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.01).sin()).collect();
        bank.slots[0] = Some(Sample::new("mono.wav", 44_100.0, mono.clone(), mono).into());
        bank.slots[7] = Some(
            Sample::new(
                "st.wav",
                48_000.0,
                vec![0.1, 0.2, 0.3],
                vec![-0.1, -0.2, -0.3],
            )
            .into(),
        );
        let json = serde_json::to_string(&bank).unwrap();
        let back: SampleBank = serde_json::from_str(&json).unwrap();
        assert_eq!(back.used(), 2);
        for i in [0, 7] {
            assert_eq!(
                **back.slots[i].as_ref().unwrap(),
                **bank.slots[i].as_ref().unwrap()
            );
        }
        assert!(back.slots[1].is_none());
    }

    #[test]
    fn bad_entries_load_as_empty_slots() {
        let json = r#"[{"name":"x","sample_rate":48000,"channels":2,"data":"AAAA"},
                      {"name":"y","sample_rate":48000,"channels":1,"data":"not base64!"},
                      null]"#;
        let bank: SampleBank = serde_json::from_str(json).unwrap();
        assert_eq!(bank.used(), 0);
    }

    #[test]
    fn extra_entries_are_ignored() {
        let json = format!("[{}]", vec!["null"; 20].join(","));
        let bank: SampleBank = serde_json::from_str(&json).unwrap();
        assert_eq!(bank.used(), 0);
    }
}
