//! Scale parsing, mode rotation, and degree-to-MIDI conversion.
//!
//! A scale is a validated, strictly increasing list of semitone offsets within
//! one octave, always beginning at zero. Named scales and their aliases are
//! matched case-sensitively; anything else is parsed as a compact custom scale
//! such as `024579b`.
//!
//! Modes rotate the scale's cyclic *step intervals* (not its absolute offsets)
//! and rebase the result at zero, so degree `0` is always the configured root.

use crate::error::{Error, Result};

/// A validated scale: ordered semitone offsets within one octave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scale {
    offsets: Vec<u32>,
}

impl Scale {
    /// The default major scale (`024579b`).
    pub fn major() -> Self {
        Scale {
            offsets: vec![0, 2, 4, 5, 7, 9, 11],
        }
    }

    /// The validated offsets, strictly increasing and beginning at `0`.
    pub fn offsets(&self) -> &[u32] {
        &self.offsets
    }

    pub fn len(&self) -> usize {
        self.offsets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.offsets.is_empty()
    }

    /// Derive the effective offsets for `mode`.
    ///
    /// The cyclic step intervals are rotated left by `mode` (Euclidean, so
    /// negative and large values wrap) and rebased at zero. A one-note scale
    /// is unaffected.
    pub fn mode_offsets(&self, mode: i64) -> Vec<u32> {
        let n = self.offsets.len();
        debug_assert!(n >= 1);
        let mut intervals = Vec::with_capacity(n);
        for i in 0..n {
            let current = self.offsets[i] as i64;
            let next = self.offsets[(i + 1) % n] as i64;
            intervals.push((next - current).rem_euclid(12) as u32);
        }
        let shift = mode.rem_euclid(n as i64) as usize;
        let mut out = Vec::with_capacity(n);
        let mut acc: u32 = 0;
        out.push(0);
        for k in 0..n.saturating_sub(1) {
            acc += intervals[(shift + k) % n];
            out.push(acc);
        }
        out
    }
}

/// Resolve a named scale or one of its exact aliases.
fn named_offsets(name: &str) -> Option<&'static [u32]> {
    Some(match name {
        "major" | "M" | "ionian" => &[0, 2, 4, 5, 7, 9, 11],
        "minor" | "m" | "aeolian" => &[0, 2, 3, 5, 7, 8, 10],
        "dorian" | "dor" => &[0, 2, 3, 5, 7, 9, 10],
        "phrygian" | "phr" => &[0, 1, 3, 5, 7, 8, 10],
        "lydian" | "lyd" => &[0, 2, 4, 6, 7, 9, 11],
        "mixolydian" | "mix" => &[0, 2, 4, 5, 7, 9, 10],
        "locrian" | "loc" => &[0, 1, 3, 5, 6, 8, 10],
        "phrygian-dominant" | "pd" => &[0, 1, 4, 5, 7, 8, 10],
        "harmonic-minor" | "hm" => &[0, 2, 3, 5, 7, 8, 11],
        "melodic-minor" | "mm" => &[0, 2, 3, 5, 7, 9, 11],
        "major-pentatonic" | "Mp" => &[0, 2, 4, 7, 9],
        "minor-pentatonic" | "mp" => &[0, 3, 5, 7, 10],
        "blues" | "b" => &[0, 3, 4, 7, 8, 10],
        "chromatic" | "c" => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        "whole-tone" | "wt" => &[0, 2, 4, 6, 8, 10],
        "diminished" | "dim" => &[0, 2, 3, 5, 6, 8, 9, 11],
        _ => return None,
    })
}

/// Parse a `scale` setting value: a canonical name, an exact alias, or a
/// compact custom offset string.
pub fn parse_scale(value: &str, line: usize) -> Result<Scale> {
    if let Some(offsets) = named_offsets(value) {
        return Ok(Scale {
            offsets: offsets.to_vec(),
        });
    }
    parse_custom(value, line)
}

fn parse_custom(value: &str, line: usize) -> Result<Scale> {
    let mut offsets: Vec<u32> = Vec::new();
    for c in value.chars() {
        let digit = match c {
            '0'..='9' => c as u32 - '0' as u32,
            'a'..='b' => 10 + c as u32 - 'a' as u32,
            _ => {
                return Err(Error::at(
                    line,
                    format!("unknown scale or invalid custom scale '{}'", value),
                ));
            }
        };
        if offsets.is_empty() && digit != 0 {
            return Err(Error::at(line, "custom scale must begin with 0"));
        }
        if let Some(&last) = offsets.last() {
            if digit <= last {
                return Err(Error::at(
                    line,
                    "custom scale offsets must strictly increase",
                ));
            }
        }
        offsets.push(digit);
    }
    if offsets.is_empty() {
        return Err(Error::at(line, "scale must contain at least one note"));
    }
    Ok(Scale { offsets })
}

/// Map an integer degree through `effective` offsets and a root MIDI value.
///
/// Positive and negative degrees wrap in octaves with Euclidean division, so
/// `degree = 0` is the root and `degree = n` is one octave above it.
pub fn degree_to_midi(effective: &[u32], root: f64, degree: i64, transpose: f64) -> f64 {
    let n = effective.len() as i64;
    let octave = degree.div_euclid(n);
    let index = degree.rem_euclid(n) as usize;
    root + 12.0 * octave as f64 + effective[index] as f64 + transpose
}

/// Map a real scale degree through `effective` offsets and a root MIDI value,
/// linearly interpolating in semitones between `floor(degree)` and
/// `floor(degree) + 1`.
///
/// Returns `None` when `degree` is non-finite or outside
/// `[-(2^53 - 1), 2^53 - 1]` (`MAX_EXACT_INT`). Integer degrees return the
/// exact same value as [`degree_to_midi`].
pub fn degree_f64_to_midi(effective: &[u32], root: f64, degree: f64) -> Option<f64> {
    if !degree.is_finite() || degree.abs() > crate::util::MAX_EXACT_INT {
        return None;
    }
    let lo = degree.floor() as i64;
    let frac = degree - lo as f64;
    let midi_lo = degree_to_midi(effective, root, lo, 0.0);
    if frac == 0.0 {
        return Some(midi_lo);
    }
    let midi_hi = degree_to_midi(effective, root, lo + 1, 0.0);
    Some(midi_lo + (midi_hi - midi_lo) * frac)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offsets(value: &str) -> Vec<u32> {
        parse_scale(value, 1).unwrap().offsets().to_vec()
    }

    fn mode_offsets(value: &str, mode: i64) -> Vec<u32> {
        parse_scale(value, 1).unwrap().mode_offsets(mode)
    }

    #[test]
    fn named_scales_and_aliases() {
        assert_eq!(offsets("major"), vec![0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(offsets("M"), offsets("major"));
        assert_eq!(offsets("minor"), vec![0, 2, 3, 5, 7, 8, 10]);
        assert_eq!(offsets("m"), offsets("minor"));
        assert_eq!(offsets("harmonic-minor"), vec![0, 2, 3, 5, 7, 8, 11]);
        assert_eq!(offsets("hm"), offsets("harmonic-minor"));
        assert_eq!(offsets("melodic-minor"), vec![0, 2, 3, 5, 7, 9, 11]);
        assert_eq!(offsets("mm"), offsets("melodic-minor"));
        assert_eq!(offsets("major-pentatonic"), vec![0, 2, 4, 7, 9]);
        assert_eq!(offsets("Mp"), offsets("major-pentatonic"));
        assert_eq!(offsets("minor-pentatonic"), vec![0, 3, 5, 7, 10]);
        assert_eq!(offsets("mp"), offsets("minor-pentatonic"));
        assert_eq!(offsets("blues"), vec![0, 3, 4, 7, 8, 10]);
        assert_eq!(offsets("b"), offsets("blues"));
        assert_eq!(offsets("chromatic"), (0..12).collect::<Vec<_>>());
        assert_eq!(offsets("c"), offsets("chromatic"));
        assert_eq!(offsets("whole-tone"), vec![0, 2, 4, 6, 8, 10]);
        assert_eq!(offsets("wt"), offsets("whole-tone"));
        assert_eq!(offsets("diminished"), vec![0, 2, 3, 5, 6, 8, 9, 11]);
        assert_eq!(offsets("dim"), offsets("diminished"));
    }

    #[test]
    fn built_in_modes_and_aliases() {
        // Ionian and aeolian are exact aliases of major and minor.
        assert_eq!(offsets("ionian"), offsets("major"));
        assert_eq!(offsets("aeolian"), offsets("minor"));
        assert_eq!(offsets("dorian"), vec![0, 2, 3, 5, 7, 9, 10]);
        assert_eq!(offsets("dor"), offsets("dorian"));
        assert_eq!(offsets("phrygian"), vec![0, 1, 3, 5, 7, 8, 10]);
        assert_eq!(offsets("phr"), offsets("phrygian"));
        assert_eq!(offsets("lydian"), vec![0, 2, 4, 6, 7, 9, 11]);
        assert_eq!(offsets("lyd"), offsets("lydian"));
        assert_eq!(offsets("mixolydian"), vec![0, 2, 4, 5, 7, 9, 10]);
        assert_eq!(offsets("mix"), offsets("mixolydian"));
        assert_eq!(offsets("locrian"), vec![0, 1, 3, 5, 6, 8, 10]);
        assert_eq!(offsets("loc"), offsets("locrian"));
        assert_eq!(offsets("phrygian-dominant"), vec![0, 1, 4, 5, 7, 8, 10]);
        assert_eq!(offsets("pd"), offsets("phrygian-dominant"));
        // The diatonic modes are rotations of the major scale.
        for (mode, name) in [
            (0, "ionian"),
            (1, "dorian"),
            (2, "phrygian"),
            (3, "lydian"),
            (4, "mixolydian"),
            (5, "aeolian"),
            (6, "locrian"),
        ] {
            assert_eq!(offsets(name), mode_offsets("major", mode));
        }
    }

    #[test]
    fn named_matching_is_case_sensitive() {
        assert_eq!(offsets("M"), offsets("major"));
        assert_eq!(offsets("m"), offsets("minor"));
        assert_eq!(offsets("Mp"), offsets("major-pentatonic"));
        assert_eq!(offsets("mp"), offsets("minor-pentatonic"));
        // Different case is not an alias.
        assert_ne!(offsets("M"), offsets("m"));
        assert_ne!(offsets("Mp"), offsets("mp"));
        assert!(parse_scale("Major", 1).is_err());
    }

    #[test]
    fn custom_scales() {
        assert_eq!(offsets("024579b"), vec![0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(offsets("0"), vec![0]);
        assert_eq!(offsets("0123456789ab"), (0..12).collect::<Vec<_>>());
        assert_eq!(offsets("02479"), vec![0, 2, 4, 7, 9]);
    }

    #[test]
    fn invalid_scales_are_rejected() {
        assert!(parse_scale("", 1).is_err());
        assert!(parse_scale("unknown", 1).is_err());
        // Uppercase custom digits, separators, missing leading zero.
        assert!(parse_scale("0C", 1).is_err());
        assert!(parse_scale("0-1", 1).is_err());
        assert!(parse_scale("0 1", 1).is_err());
        assert!(parse_scale("1", 1).is_err());
        assert!(parse_scale("12", 1).is_err());
        // Duplicate and decreasing offsets.
        assert!(parse_scale("00", 1).is_err());
        assert!(parse_scale("021", 1).is_err());
        // Above the one-octave range.
        assert!(parse_scale("0c", 1).is_err());
        // Trailing/'z' characters are reserved, not scale digits.
        assert!(parse_scale("0z", 1).is_err());
    }

    #[test]
    fn major_modes_rotate_intervals_and_rebase() {
        assert_eq!(mode_offsets("major", 0), vec![0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(mode_offsets("major", 1), vec![0, 2, 3, 5, 7, 9, 10]);
        assert_eq!(mode_offsets("major", 2), vec![0, 1, 3, 5, 7, 8, 10]);
        // Mode wraps by the number of notes.
        assert_eq!(mode_offsets("major", 7), mode_offsets("major", 0));
        assert_eq!(mode_offsets("major", -1), mode_offsets("major", 6));
        assert_eq!(mode_offsets("major", 8), mode_offsets("major", 1));
    }

    #[test]
    fn custom_modes_and_single_note() {
        assert_eq!(mode_offsets("03478a", 1), vec![0, 1, 4, 5, 7, 9]);
        assert_eq!(mode_offsets("0", 5), vec![0]);
        assert_eq!(mode_offsets("0", -3), vec![0]);
    }

    #[test]
    fn degree_wrapping() {
        let major = parse_scale("major", 1).unwrap();
        let effective = major.mode_offsets(0);
        assert_eq!(degree_to_midi(&effective, 60.0, 0, 0.0), 60.0);
        assert_eq!(degree_to_midi(&effective, 60.0, 7, 0.0), 72.0);
        assert_eq!(degree_to_midi(&effective, 60.0, -1, 0.0), 59.0);
        assert_eq!(degree_to_midi(&effective, 60.0, 1, 0.0), 62.0);
        // Fractional transposition is added directly.
        assert_eq!(degree_to_midi(&effective, 60.0, 0, 0.5), 60.5);
    }

    #[test]
    fn degree_f64_matches_integer_degrees() {
        let major = parse_scale("major", 1).unwrap();
        let effective = major.mode_offsets(0);
        for degree in [-9i64, -2, -1, 0, 1, 2, 6, 7, 8, 13] {
            assert_eq!(
                degree_f64_to_midi(&effective, 60.0, degree as f64),
                Some(degree_to_midi(&effective, 60.0, degree, 0.0))
            );
        }
        assert_eq!(degree_f64_to_midi(&effective, 60.0, 6.0), Some(71.0));
    }

    #[test]
    fn degree_f64_interpolates_in_major() {
        let major = parse_scale("major", 1).unwrap();
        let effective = major.mode_offsets(0);
        let map = |degree| degree_f64_to_midi(&effective, 60.0, degree).unwrap();
        // Whole-step midpoint C4-D4.
        assert_eq!(map(0.5), 61.0);
        // Half-step midpoint E4-F4.
        assert_eq!(map(2.5), 64.5);
        // Octave wrap B4-C5.
        assert_eq!(map(6.5), 71.5);
        // Negative degrees across the octave boundary.
        assert_eq!(map(-0.5), 59.5);
        assert_eq!(map(-1.5), 58.0);
        // Continuity at zero for a tiny negative value.
        assert_eq!(map(-1e-20), 60.0);
    }

    #[test]
    fn degree_f64_handles_single_note_and_chromatic_scales() {
        // A one-note scale moves an octave per integer degree.
        let single = parse_scale("0", 1).unwrap();
        let single = single.mode_offsets(0);
        assert_eq!(degree_f64_to_midi(&single, 60.0, 0.5), Some(66.0));
        assert_eq!(degree_f64_to_midi(&single, 60.0, -0.25), Some(57.0));

        // A chromatic scale is a plain semitone mapping.
        let chromatic = parse_scale("chromatic", 1).unwrap();
        let chromatic = chromatic.mode_offsets(0);
        for degree in [-3.25, -0.5, 0.0, 0.75, 2.5, 11.125] {
            assert_eq!(
                degree_f64_to_midi(&chromatic, 60.0, degree),
                Some(60.0 + degree)
            );
        }
    }

    #[test]
    fn degree_f64_rejects_out_of_range_and_non_finite() {
        let major = parse_scale("major", 1).unwrap();
        let effective = major.mode_offsets(0);
        let max = crate::util::MAX_EXACT_INT;
        assert!(degree_f64_to_midi(&effective, 60.0, f64::NAN).is_none());
        assert!(degree_f64_to_midi(&effective, 60.0, f64::INFINITY).is_none());
        assert!(degree_f64_to_midi(&effective, 60.0, f64::NEG_INFINITY).is_none());
        assert!(degree_f64_to_midi(&effective, 60.0, max + 1.0).is_none());
        assert!(degree_f64_to_midi(&effective, 60.0, -(max + 1.0)).is_none());
        assert!(degree_f64_to_midi(&effective, 60.0, max).is_some());
        assert!(degree_f64_to_midi(&effective, 60.0, -max).is_some());
    }
}
