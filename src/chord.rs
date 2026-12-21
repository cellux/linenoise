//! Named chord-quality symbols and their interval tables.
//!
//! A `Note:quality` token (`C3:m9`) expands to the absolute MIDI values of the
//! chord's voices. Quality matching is case-sensitive so `M` / `M7` / `M9`
//! (major) stay distinct from `m` / `m7` / `m9` (minor).

use crate::error::{Error, Result};
use crate::params::try_parse_note_literal;

/// Semitone offsets above the root for a named chord quality.
pub fn quality_offsets(name: &str) -> Option<&'static [i64]> {
    Some(match name {
        "5" => &[0, 7],
        "maj" | "M" => &[0, 4, 7],
        "m" | "min" => &[0, 3, 7],
        "dim" => &[0, 3, 6],
        "aug" => &[0, 4, 8],
        "sus2" => &[0, 2, 7],
        "sus4" => &[0, 5, 7],
        "6" => &[0, 4, 7, 9],
        "m6" => &[0, 3, 7, 9],
        "add9" => &[0, 4, 7, 14],
        "madd9" => &[0, 3, 7, 14],
        "7" => &[0, 4, 7, 10],
        "maj7" | "M7" => &[0, 4, 7, 11],
        "m7" => &[0, 3, 7, 10],
        "mM7" | "mmaj7" => &[0, 3, 7, 11],
        "dim7" => &[0, 3, 6, 9],
        "m7b5" | "hdim7" => &[0, 3, 6, 10],
        "7sus4" => &[0, 5, 7, 10],
        "9" => &[0, 4, 7, 10, 14],
        "maj9" | "M9" => &[0, 4, 7, 11, 14],
        "m9" => &[0, 3, 7, 10, 14],
        "7b9" => &[0, 4, 7, 10, 13],
        "7#9" => &[0, 4, 7, 10, 15],
        "7b13" => &[0, 4, 7, 10, 20],
        "11" => &[0, 4, 7, 10, 14, 17],
        "m11" => &[0, 3, 7, 10, 14, 17],
        "maj7#11" => &[0, 4, 7, 11, 18],
        "13" => &[0, 4, 7, 10, 14, 21],
        _ => return None,
    })
}

/// Expand a `Note:quality` token into absolute MIDI values.
///
/// Returns `Ok(None)` when `token` has no `:`. A token with a colon but an
/// incomplete note name or an unknown quality is an error.
pub fn try_parse_named_chord(token: &str, line: usize) -> Result<Option<Vec<f64>>> {
    let Some((note, quality)) = token.split_once(':') else {
        return Ok(None);
    };
    let Some((root, len)) = try_parse_note_literal(note.as_bytes(), 0, line)? else {
        return Err(Error::at(
            line,
            format!("unknown chord quality '{}'", quality),
        ));
    };
    if len != note.len() {
        return Err(Error::at(line, "expected a complete note name before ':'"));
    }
    let Some(offsets) = quality_offsets(quality) else {
        return Err(Error::at(
            line,
            format!("unknown chord quality '{}'", quality),
        ));
    };
    Ok(Some(
        offsets.iter().map(|offset| root + *offset as f64).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(token: &str) -> Vec<f64> {
        try_parse_named_chord(token, 1).unwrap().unwrap()
    }

    #[test]
    fn triad_and_power_qualities() {
        assert_eq!(chord("C3:5"), vec![48.0, 55.0]);
        assert_eq!(chord("C3:maj"), vec![48.0, 52.0, 55.0]);
        assert_eq!(chord("C3:M"), chord("C3:maj"));
        assert_eq!(chord("C3:m"), vec![48.0, 51.0, 55.0]);
        assert_eq!(chord("C3:min"), chord("C3:m"));
        assert_eq!(chord("C3:dim"), vec![48.0, 51.0, 54.0]);
        assert_eq!(chord("C3:aug"), vec![48.0, 52.0, 56.0]);
        assert_eq!(chord("C3:sus2"), vec![48.0, 50.0, 55.0]);
        assert_eq!(chord("C3:sus4"), vec![48.0, 53.0, 55.0]);
    }

    #[test]
    fn sixth_seventh_and_extended_qualities() {
        assert_eq!(chord("C3:6"), vec![48.0, 52.0, 55.0, 57.0]);
        assert_eq!(chord("C3:m6"), vec![48.0, 51.0, 55.0, 57.0]);
        assert_eq!(chord("C3:add9"), vec![48.0, 52.0, 55.0, 62.0]);
        assert_eq!(chord("C3:madd9"), vec![48.0, 51.0, 55.0, 62.0]);
        assert_eq!(chord("C3:7"), vec![48.0, 52.0, 55.0, 58.0]);
        assert_eq!(chord("C3:M7"), vec![48.0, 52.0, 55.0, 59.0]);
        assert_eq!(chord("C3:m7"), vec![48.0, 51.0, 55.0, 58.0]);
        assert_eq!(chord("C3:mM7"), vec![48.0, 51.0, 55.0, 59.0]);
        assert_eq!(chord("C3:mmaj7"), chord("C3:mM7"));
        assert_eq!(chord("C3:dim7"), vec![48.0, 51.0, 54.0, 57.0]);
        assert_eq!(chord("C3:m7b5"), vec![48.0, 51.0, 54.0, 58.0]);
        assert_eq!(chord("C3:hdim7"), chord("C3:m7b5"));
        assert_eq!(chord("C3:7sus4"), vec![48.0, 53.0, 55.0, 58.0]);
        assert_eq!(chord("C3:9"), vec![48.0, 52.0, 55.0, 58.0, 62.0]);
        assert_eq!(chord("C3:M9"), vec![48.0, 52.0, 55.0, 59.0, 62.0]);
        assert_eq!(chord("C3:m9"), vec![48.0, 51.0, 55.0, 58.0, 62.0]);
        assert_eq!(chord("C3:7b9"), vec![48.0, 52.0, 55.0, 58.0, 61.0]);
        assert_eq!(chord("C3:7#9"), vec![48.0, 52.0, 55.0, 58.0, 63.0]);
        assert_eq!(chord("C3:7b13"), vec![48.0, 52.0, 55.0, 58.0, 68.0]);
        assert_eq!(chord("C3:11"), vec![48.0, 52.0, 55.0, 58.0, 62.0, 65.0]);
        assert_eq!(chord("C3:m11"), vec![48.0, 51.0, 55.0, 58.0, 62.0, 65.0]);
        assert_eq!(chord("C3:maj7#11"), vec![48.0, 52.0, 55.0, 59.0, 66.0]);
        assert_eq!(chord("C3:13"), vec![48.0, 52.0, 55.0, 58.0, 62.0, 69.0]);
    }

    #[test]
    fn quality_matching_is_case_sensitive() {
        assert_ne!(chord("C3:M7"), chord("C3:m7"));
        assert_ne!(chord("C3:M"), chord("C3:m"));
        assert_ne!(chord("C3:M9"), chord("C3:m9"));
    }

    #[test]
    fn non_chords_and_errors() {
        assert!(try_parse_named_chord("C3", 1).unwrap().is_none());
        assert!(try_parse_named_chord("60", 1).unwrap().is_none());
        let err = try_parse_named_chord("C3:foo", 4).unwrap_err();
        assert_eq!(err.line, Some(4));
        assert!(err.message.contains("unknown chord quality 'foo'"));
        // Missing octave.
        assert!(try_parse_named_chord("C:m9", 1).is_err());
    }
}
