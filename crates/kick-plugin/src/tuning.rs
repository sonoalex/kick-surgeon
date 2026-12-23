//! Notes and frequencies for tuning the kick: note names with cents, parsing what a user types
//! ("F1", "A#0 +20", "Gb1 -15¢", "43.65 Hz"), and snapping to the nearest semitone.
//!
//! Equal temperament, A4 = 440 Hz, MIDI note numbers (C4 = 60).

const NAMES: [&str; 12] = [
    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
];

/// The (fractional) MIDI note of a frequency.
pub fn midi_of(hz: f32) -> f32 {
    69.0 + 12.0 * (hz.max(1e-3) / 440.0).log2()
}

/// The frequency of a (fractional) MIDI note.
pub fn hz_of(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

/// The frequency of the nearest semitone.
pub fn snapped(hz: f32) -> f32 {
    hz_of(midi_of(hz).round())
}

/// Note name and cents offset for a frequency, e.g. ("F1", " +3¢"); the cents are empty when
/// the frequency is on the note (within half a cent).
pub fn note_name(hz: f32) -> (String, String) {
    let midi = midi_of(hz);
    let nearest = midi.round();
    let cents = ((midi - nearest) * 100.0).round() as i32;
    let n = nearest as i32;
    let name = format!(
        "{}{}",
        NAMES[n.rem_euclid(12) as usize],
        n.div_euclid(12) - 1
    );
    let cents = if cents == 0 {
        String::new()
    } else {
        format!(" {cents:+}¢")
    };
    (name, cents)
}

/// Reads a frequency typed as a note ("F1", "f#1", "Gb0", "A♯0 +20", "F1-15c", "F1 +12¢") or as
/// a number of hertz ("43.6", "43.6 Hz", "43.6hz").
pub fn parse(text: &str) -> Option<f32> {
    let s = text.trim();
    let lower = s.to_ascii_lowercase();
    let number = lower.trim_end_matches("hz").trim();
    if let Ok(hz) = number.parse::<f32>() {
        return (hz.is_finite() && hz > 0.0).then_some(hz);
    }
    parse_note(s)
}

fn parse_note(s: &str) -> Option<f32> {
    let mut chars = s.chars().peekable();
    let semitone = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut accidental = 0;
    while let Some(&c) = chars.peek() {
        match c {
            '#' | '♯' => accidental += 1,
            'b' | '♭' => accidental -= 1,
            _ => break,
        }
        chars.next();
    }
    // Octave: optional minus sign, then digits.
    let mut octave = String::new();
    if chars.peek() == Some(&'-') {
        octave.push('-');
        chars.next();
    }
    while let Some(&c) = chars.peek() {
        if !c.is_ascii_digit() {
            break;
        }
        octave.push(c);
        chars.next();
    }
    let octave: i32 = octave.parse().ok()?;
    // Optional cents: "+20", "-15c", " +12¢", "+5 cents".
    let rest: String = chars.collect();
    let rest = rest.trim().to_ascii_lowercase();
    let rest = rest
        .trim_end_matches("cents")
        .trim_end_matches('c')
        .trim_end_matches('¢')
        .trim();
    let cents: f32 = if rest.is_empty() {
        0.0
    } else {
        rest.trim_start_matches('+').trim().parse().ok()?
    };
    if cents.abs() > 100.0 {
        return None;
    }
    let midi = (octave + 1) * 12 + semitone + accidental;
    Some(hz_of(midi as f32 + cents / 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn note_names() {
        assert_eq!(note_name(440.0).0, "A4");
        assert_eq!(note_name(43.65).0, "F1");
        assert_eq!(note_name(43.65).1, "");
        assert_eq!(note_name(32.70).0, "C1");
        assert_eq!(note_name(hz_of(29.03)), ("F1".into(), " +3¢".into()));
    }

    #[test]
    fn typed_notes_and_hertz() {
        assert!(close(parse("A4").unwrap(), 440.0));
        assert!(close(parse("f1").unwrap(), 43.654));
        assert!(close(parse("F#1").unwrap(), parse("Gb1").unwrap()));
        assert!(close(parse("A♯0").unwrap(), parse("Bb0").unwrap()));
        assert!(close(parse("F1 +100").unwrap(), parse("F#1").unwrap()));
        assert!(close(parse("F1-15c").unwrap(), hz_of(29.0 - 0.15)));
        assert!(close(parse("F1 +12¢").unwrap(), hz_of(29.12)));
        assert!(close(parse("43.6 Hz").unwrap(), 43.6));
        assert!(close(parse("55hz").unwrap(), 55.0));
        assert!(close(parse("C-1").unwrap(), hz_of(0.0)));
        for bad in ["", "H1", "F", "F1 +abc", "F1 +300", "-5", "0"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn snapping_lands_on_the_nearest_semitone() {
        assert!(close(snapped(44.0), parse("F1").unwrap()));
        assert!(close(snapped(45.5), parse("F#1").unwrap()));
        let (_, cents) = note_name(snapped(51.3));
        assert_eq!(cents, "");
    }
}
