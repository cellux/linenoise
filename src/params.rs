//! Parameter-specific parsers for `pitch`, `amp`, and `dur`.
//!
//! A slot string is interpreted differently depending on the parameter that
//! references it: for `pitch` each character is a base-36 semitone offset
//! (with `.` meaning a rest), while for `amp` each character is a base-36
//! amplitude (`0` -> 0.0, `z` -> 1.0, `.` -> 0.0). A `dur` sequence uses the
//! numeric base-36 mapping (`0` -> 0.0 through `z` -> 35.0) and rejects `.`,
//! because a rest is never a valid duration multiplier.

use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::util::base36_value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqKind {
    Pitch,
    /// A scale-degree sequence: like `Pitch`, base-36 digits with `.` as a rest.
    Degree,
    /// A semitone-transpose sequence: like `Pitch`, digits with `.` as a rest.
    Transpose,
    Amp,
    /// A per-note duration multiplier: numeric base-36 digits (`0`..`z` map to
    /// `0`..`35`). A `.` is rejected rather than treated as a rest.
    Duration,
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
                SeqKind::Pitch | SeqKind::Degree | SeqKind::Transpose => None,
                SeqKind::Amp => Some(0.0),
                SeqKind::Duration => {
                    return Err(Error::at(line, "'.' is not a valid duration value"))
                }
            });
        } else if let Some(digit) = base36_value(c) {
            values.push(match kind {
                SeqKind::Pitch | SeqKind::Degree | SeqKind::Transpose | SeqKind::Duration => {
                    Some(digit as f64)
                }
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

    match parse_base(value, line)? {
        Some((base, len)) => {
            let rest = &value[len..];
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

/// Parse a leading absolute pitch base.
///
/// Returns the absolute MIDI value and the number of bytes consumed, or `None`
/// when the value does not begin with a note name or unsigned MIDI number.
fn parse_base(value: &str, line: usize) -> Result<Option<(f64, usize)>> {
    let bytes = value.as_bytes();
    let mut pos = 0usize;

    let Some(&first) = bytes.first() else {
        return Ok(None);
    };

    if (b'A'..=b'G').contains(&first) {
        let mut pitch_class = match first {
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
        let midi = ((octave + 1) * 12 + pitch_class as i64) as f64;
        Ok(Some((midi, pos)))
    } else if first.is_ascii_digit() {
        let number_start = pos;
        while matches!(bytes.get(pos), Some(c) if c.is_ascii_digit()) {
            pos += 1;
        }
        let midi: i64 = value[number_start..pos]
            .parse()
            .map_err(|_| Error::at(line, "invalid MIDI note number"))?;
        Ok(Some((midi as f64, pos)))
    } else {
        Ok(None)
    }
}

/// Parse a complete absolute pitch base for a `root` setting.
///
/// Accepts the same note-name and unsigned-MIDI syntax as a pitch base, but
/// requires the whole value to be consumed. The result is not range-clamped.
pub fn parse_root(value: &str, line: usize) -> Result<f64> {
    match parse_base(value, line)? {
        Some((base, len)) if len == value.len() => Ok(base),
        _ => Err(Error::at(
            line,
            "root must be a complete note name or MIDI note number",
        )),
    }
}

/// A per-step numeric parameter (degree or transpose) that may be a rest.
#[derive(Debug, Clone, PartialEq)]
pub enum StepExpr {
    /// A constant rest (`.`).
    Rest,
    /// A numeric expression evaluated independently for each step.
    Expr(Expr),
}

impl StepExpr {
    /// The distinct slot references contained in this parameter, in order.
    pub fn slots(&self) -> Vec<String> {
        match self {
            StepExpr::Rest => Vec::new(),
            StepExpr::Expr(expr) => expr.slots(),
        }
    }

    /// Evaluate the parameter for one step; `None` is a rest.
    pub fn eval<F>(&self, line: usize, resolve: &F) -> Result<Option<f64>>
    where
        F: Fn(&str) -> Option<f64>,
    {
        match self {
            StepExpr::Rest => Ok(None),
            StepExpr::Expr(expr) => expr::eval(expr, line, resolve),
        }
    }
}

/// Parse a `degree` or `transpose` value: `.` is a rest, anything else is a
/// numeric expression.
pub fn parse_step_expr(value: &str, line: usize) -> Result<StepExpr> {
    if value == "." {
        Ok(StepExpr::Rest)
    } else {
        Ok(StepExpr::Expr(expr::parse_expr(value, line)?))
    }
}

/// A reusable numeric per-note duration multiplier.
///
/// This is the representation shared by duration-bearing parameters. It holds a
/// constant or a slot-referencing expression, resolved once per note with the
/// command prefix. Unlike pitch-like parameters a rest is never a valid
/// duration, so `.` is rejected at parse time and a slot that resolves to a rest
/// is rejected during evaluation. The trailing `|` holding modifier on a
/// duration sequence is handled by [`parse_slot_seq`].
#[derive(Debug, Clone, PartialEq)]
pub struct DurationSpec {
    expr: Expr,
}

impl DurationSpec {
    /// The default multiplier of exactly one `step`.
    pub fn one() -> Self {
        DurationSpec {
            expr: Expr::Num(1.0),
        }
    }

    /// The distinct slot references contained in this parameter, in order.
    pub fn slots(&self) -> Vec<String> {
        self.expr.slots()
    }

    /// Evaluate the multiplier for one note.
    ///
    /// `resolve` maps a slot reference to its value for the current note. A rest
    /// (a `.` slot) is reported as an error rather than silently skipped, as is a
    /// non-finite or non-positive result.
    pub fn eval<F>(&self, line: usize, resolve: &F) -> Result<f64>
    where
        F: Fn(&str) -> Option<f64>,
    {
        match expr::eval(&self.expr, line, resolve)? {
            None => Err(Error::at(line, "duration must not be a rest")),
            Some(value) => Ok(value),
        }
    }
}

/// Parse a `dur` value: a numeric expression, never a literal rest.
pub fn parse_duration_spec(value: &str, line: usize) -> Result<DurationSpec> {
    if value == "." {
        return Err(Error::at(line, "duration must not be a rest"));
    }
    Ok(DurationSpec {
        expr: expr::parse_expr(value, line)?,
    })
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

        // Degree and transpose sequences are pitch-like: digits with `.` rests.
        let s = parse_slot_seq("0.2", SeqKind::Degree, 1).unwrap();
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(1), None);
        assert_eq!(s.at(2), Some(2.0));
        let s = parse_slot_seq("0b", SeqKind::Transpose, 1).unwrap();
        assert_eq!(s.at(1), Some(11.0));
    }

    #[test]
    fn rejects_bad_slot_content() {
        assert!(parse_slot_seq("", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("|", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("0|1", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("0 1", SeqKind::Pitch, 1).is_err());
    }

    #[test]
    fn duration_slot_sequences_use_numeric_base36() {
        let s = parse_slot_seq("123", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s.at(0), Some(1.0));
        assert_eq!(s.at(1), Some(2.0));
        assert_eq!(s.at(2), Some(3.0));
        assert_eq!(s.at(3), Some(1.0)); // cycles

        let s = parse_slot_seq("a", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.at(0), Some(10.0));

        let s = parse_slot_seq("0z|", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(1), Some(35.0));
        assert_eq!(s.at(5), Some(35.0)); // holds
    }

    #[test]
    fn duration_slots_reject_rests() {
        let err = parse_slot_seq("1.2", SeqKind::Duration, 7).unwrap_err();
        assert_eq!(err.line, Some(7));
        assert!(err.message.contains("duration"));
        assert!(parse_slot_seq("|", SeqKind::Duration, 1).is_err());
    }

    #[test]
    fn duration_specs() {
        assert_eq!(DurationSpec::one().slots(), Vec::<String>::new());
        assert_eq!(DurationSpec::one().eval(1, &|_| None).unwrap(), 1.0);

        let spec = parse_duration_spec("1/16", 1).unwrap();
        assert_eq!(spec.eval(1, &|_| None).unwrap(), 0.0625);

        let spec = parse_duration_spec("&d/16", 1).unwrap();
        assert_eq!(spec.slots(), vec!["d"]);
        assert_eq!(spec.eval(1, &|_| Some(32.0)).unwrap(), 2.0);

        // A literal rest is not a duration.
        let err = parse_duration_spec(".", 3).unwrap_err();
        assert_eq!(err.line, Some(3));

        // A slot that resolves to a rest is reported during evaluation.
        assert!(spec.eval(1, &|_| None).is_err());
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
        match parse_pitch("&0", 1).unwrap() {
            PitchSpec::Expr { base, .. } => assert_eq!(base, 69.0),
            _ => panic!(),
        }
        assert_eq!(parse_pitch(".", 1).unwrap(), PitchSpec::Rest);
    }

    #[test]
    fn roots() {
        assert_eq!(parse_root("C4", 1).unwrap(), 60.0);
        assert_eq!(parse_root("C-4", 1).unwrap(), 60.0);
        assert_eq!(parse_root("C#4", 1).unwrap(), 61.0);
        assert_eq!(parse_root("Db3", 1).unwrap(), 49.0);
        assert_eq!(parse_root("60", 1).unwrap(), 60.0);
        // Note names without an octave, expressions, and trailing text are
        // rejected: a root is a complete absolute base.
        assert!(parse_root("C", 1).is_err());
        assert!(parse_root("60+1", 1).is_err());
        assert!(parse_root("C4#", 1).is_err());
        assert!(parse_root(".", 1).is_err());
        assert!(parse_root("-1", 1).is_err());
        assert!(parse_root("", 1).is_err());
    }

    #[test]
    fn step_expressions() {
        assert_eq!(parse_step_expr(".", 1).unwrap(), StepExpr::Rest);
        assert_eq!(
            parse_step_expr("1+1", 1).unwrap(),
            StepExpr::Expr(Expr::Add(
                Box::new(Expr::Num(1.0)),
                Box::new(Expr::Num(1.0))
            ))
        );
        assert_eq!(parse_step_expr("&0", 1).unwrap().slots(), vec!["0"]);
        assert_eq!(StepExpr::Rest.slots(), Vec::<String>::new());
        assert!(parse_step_expr("", 1).is_err());
    }

    #[test]
    fn frequencies() {
        assert!((midi_to_freq(69.0) - 440.0).abs() < 1e-9);
        assert!((midi_to_freq(60.0) - 261.6255653005986).abs() < 1e-6);
    }
}
