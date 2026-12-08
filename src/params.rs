//! Parameter-specific parsers for `pitch` and `amp`.
//!
//! A slot string is interpreted differently depending on the parameter that
//! references it: for `pitch` each character is a base-36 semitone offset
//! (with `.` meaning a rest), while for `amp` each character is a base-36
//! amplitude (`0` -> 0.0, `z` -> 1.0, `.` -> 0.0).

use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::util::base36_value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqKind {
    Pitch,
    Amp,
}

/// A slot value parsed as a per-step sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotSeq {
    values: Vec<Option<f64>>,
    cycling: bool,
}

impl SlotSeq {
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Value for `step`, applying cycling or final-value holding.
    pub fn at(&self, step: usize) -> Option<f64> {
        if self.cycling {
            self.values[step % self.values.len()]
        } else {
            self.values[step.min(self.values.len() - 1)]
        }
    }
}

/// Parse a slot value into a sequence.
///
/// A trailing `|` marks the sequence as non-cycling: once exhausted the final
/// value is held instead of wrapping around.
pub fn parse_slot_seq(value: &str, kind: SeqKind, line: usize) -> Result<SlotSeq> {
    let mut text = value;
    let mut cycling = true;
    if let Some(stripped) = text.strip_suffix('|') {
        cycling = false;
        text = stripped;
    }
    if text.is_empty() {
        return Err(Error::at(line, "slot value is empty"));
    }
    let mut values = Vec::new();
    for c in text.chars() {
        if c == '|' {
            return Err(Error::at(
                line,
                "'|' is only allowed at the end of a slot value",
            ));
        }
        if c == '.' {
            values.push(match kind {
                SeqKind::Pitch => None,
                SeqKind::Amp => Some(0.0),
            });
        } else if let Some(digit) = base36_value(c) {
            values.push(match kind {
                SeqKind::Pitch => Some(digit as f64),
                SeqKind::Amp => Some(digit as f64 / 35.0),
            });
        } else {
            return Err(Error::at(
                line,
                format!("invalid character '{}' in slot value", c),
            ));
        }
    }
    Ok(SlotSeq { values, cycling })
}

/// A parsed `pitch` parameter.
#[derive(Debug, Clone, PartialEq)]
pub enum PitchSpec {
    /// A constant rest.
    Rest,
    /// A base MIDI note plus a per-step semitone offset expression.
    Expr { base: f64, offset: Expr },
}

/// Parse a `pitch` value into a base note plus offset expression.
///
/// A leading note name (`C4`, `C#4`, `Db3`, `C-4`) or an unsigned integer
/// (a MIDI note number) forms the base. Anything else is treated as an
/// offset expression from the default concert pitch `A4`.
pub fn parse_pitch(value: &str, line: usize) -> Result<PitchSpec> {
    if value == "." {
        return Ok(PitchSpec::Rest);
    }

    let bytes = value.as_bytes();
    let mut pos = 0usize;
    let mut base: Option<f64> = None;

    if let Some(&first) = bytes.first() {
        if (b'A'..=b'G').contains(&first) {
            let pitch_class = match first {
                b'C' => 0,
                b'D' => 2,
                b'E' => 4,
                b'F' => 5,
                b'G' => 7,
                b'A' => 9,
                b'B' => 11,
                _ => unreachable!(),
            };
            pos += 1;
            let mut pitch_class = pitch_class;
            if let Some(&accidental) = bytes.get(pos) {
                if accidental == b'#' || accidental == b'b' {
                    pitch_class += if accidental == b'#' { 1 } else { -1 };
                    pos += 1;
                }
            }
            // `C-4` is an accepted alias for `C4`.
            if bytes.get(pos) == Some(&b'-') {
                pos += 1;
            }
            let octave_start = pos;
            while matches!(bytes.get(pos), Some(c) if c.is_ascii_digit()) {
                pos += 1;
            }
            if pos == octave_start {
                return Err(Error::at(line, "expected an octave number in note name"));
            }
            let octave: i64 = value[octave_start..pos]
                .parse()
                .map_err(|_| Error::at(line, "invalid octave number"))?;
            base = Some(((octave + 1) * 12 + pitch_class as i64) as f64);
        } else if first.is_ascii_digit() {
            let number_start = pos;
            while matches!(bytes.get(pos), Some(c) if c.is_ascii_digit()) {
                pos += 1;
            }
            let midi: i64 = value[number_start..pos]
                .parse()
                .map_err(|_| Error::at(line, "invalid MIDI note number"))?;
            base = Some(midi as f64);
        }
    }

    let rest = &value[pos..];
    match base {
        Some(base) => {
            if rest.is_empty() {
                Ok(PitchSpec::Expr {
                    base,
                    offset: Expr::Num(0.0),
                })
            } else if rest.starts_with('+') || rest.starts_with('-') {
                let offset = expr::parse_expr(rest, line)?;
                Ok(PitchSpec::Expr { base, offset })
            } else {
                Err(Error::at(
                    line,
                    format!(
                        "unexpected '{}' after pitch base",
                        rest.chars().next().unwrap()
                    ),
                ))
            }
        }
        None => {
            let offset = expr::parse_expr(value, line)?;
            Ok(PitchSpec::Expr { base: 69.0, offset })
        }
    }
}

/// Convert a MIDI note number to frequency in Hz (A4 = 69 = 440 Hz).
pub fn midi_to_freq(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_sequences() {
        let s = parse_slot_seq("01234567", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.len(), 8);
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(7), Some(7.0));
        assert_eq!(s.at(8), Some(0.0)); // cycles

        let s = parse_slot_seq("0z|", SeqKind::Amp, 1).unwrap();
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(1), Some(1.0));
        assert_eq!(s.at(5), Some(1.0)); // holds

        let s = parse_slot_seq("0.1", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(1), None);
    }

    #[test]
    fn rejects_bad_slot_content() {
        assert!(parse_slot_seq("", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("|", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("0|1", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("0 1", SeqKind::Pitch, 1).is_err());
    }

    #[test]
    fn note_names() {
        let a4 = parse_pitch("A4", 1).unwrap();
        assert_eq!(
            a4,
            PitchSpec::Expr {
                base: 69.0,
                offset: Expr::Num(0.0)
            }
        );
        assert_eq!(
            parse_pitch("C4", 1).unwrap(),
            parse_pitch("C-4", 1).unwrap()
        );
        assert_eq!(
            parse_pitch("C#4", 1).unwrap(),
            parse_pitch("Db4", 1).unwrap()
        );
        match parse_pitch("C4+12", 1).unwrap() {
            PitchSpec::Expr { base, .. } => assert_eq!(base, 60.0),
            _ => panic!(),
        }
    }

    #[test]
    fn midi_bases_and_default() {
        assert_eq!(parse_pitch("69", 1).unwrap(), parse_pitch("A4", 1).unwrap());
        match parse_pitch("$0", 1).unwrap() {
            PitchSpec::Expr { base, .. } => assert_eq!(base, 69.0),
            _ => panic!(),
        }
        assert_eq!(parse_pitch(".", 1).unwrap(), PitchSpec::Rest);
    }

    #[test]
    fn frequencies() {
        assert!((midi_to_freq(69.0) - 440.0).abs() < 1e-9);
        assert!((midi_to_freq(60.0) - 261.6255653005986).abs() < 1e-6);
    }
}
