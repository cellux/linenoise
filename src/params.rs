//! Parameter-specific parsers for `pitch`, `amp`, `dur`, `step`, and sources.
//!
//! A slot string is interpreted differently depending on the parameter that
//! references it: for `pitch` each character is a base-36 semitone offset
//! (with `.` meaning a rest), while for `amp` each character is a base-36
//! amplitude (`0` -> 0.0, `z` -> 1.0, `.` -> 0.0). A duration-bearing
//! parameter uses the numeric base-36 mapping and rejects `.`.
//!
//! Durations are typed values with a `b` (beats) or `s` (seconds) unit. A timed
//! expression supports duration/number multiplication and division, duration
//! addition and subtraction, and slot references that make the result
//! per-note. `dur` and `step` are the parameters that consume them.

use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::source::Curve;
use crate::util::base36_value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqKind {
    Pitch,
    /// A scale-degree sequence: like `Pitch`, base-36 digits with `.` as a rest.
    Degree,
    /// A semitone-transpose sequence: like `Pitch`, digits with `.` as a rest.
    Transpose,
    Amp,
    /// Numeric base-36 digits (`0`..`z` map to `0`..`35`). A `.` is rejected
    /// rather than treated as a rest; used for duration and tie sequences.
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

impl PitchSpec {
    /// The distinct slot references contained in this parameter, in order.
    pub fn slots(&self) -> Vec<String> {
        match self {
            PitchSpec::Rest => Vec::new(),
            PitchSpec::Expr { offset, .. } => offset.slots(),
        }
    }
}

/// Parse a `pitch` value into a base note plus offset expression.
///
/// A leading case-insensitive note name (`C4`, `C#4`, `Db3`, `C-4`) or an
/// unsigned integer (a MIDI note number) forms the base. Anything else is
/// treated as an offset expression from the default concert pitch `A4`.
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
/// Note-name letters and flat accidentals are case-insensitive.
fn parse_base(value: &str, line: usize) -> Result<Option<(f64, usize)>> {
    let bytes = value.as_bytes();
    let mut pos = 0usize;

    let Some(&first) = bytes.first() else {
        return Ok(None);
    };

    let first = first.to_ascii_uppercase();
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
            if accidental == b'#' || accidental == b'b' || accidental == b'B' {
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

/// A per-step numeric parameter (degree, transpose, or tie) that may be a rest.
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

/// Parse a `tie` value: a numeric base-36 expression. `.` is invalid because
/// tie is boolean data rather than a rest-capable parameter.
pub fn parse_tie_expr(value: &str, line: usize) -> Result<StepExpr> {
    if value == "." {
        return Err(Error::at(line, "'.' is not a valid tie value"));
    }
    Ok(StepExpr::Expr(expr::parse_expr(value, line)?))
}

// --- Typed durations ---

/// The unit of a duration value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Beats,
    Seconds,
}

/// A value produced by a timed expression: either a plain number or a duration
/// already converted to seconds using the command's `bpm`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimedValue {
    Num(f64),
    Dur(f64),
}

/// A unit-aware timed expression.
///
/// Duration/number and number/duration multiplication, duration/number
/// division, and duration addition and subtraction are typed; `dur * dur` and
/// `num / dur` are rejected.
#[derive(Debug, Clone, PartialEq)]
pub enum TimedExpr {
    Num(f64),
    Dur(f64, Unit),
    Slot(String),
    Neg(Box<TimedExpr>),
    Add(Box<TimedExpr>, Box<TimedExpr>),
    Sub(Box<TimedExpr>, Box<TimedExpr>),
    Mul(Box<TimedExpr>, Box<TimedExpr>),
    Div(Box<TimedExpr>, Box<TimedExpr>),
}

impl TimedExpr {
    /// The distinct slot references contained in this expression, in order.
    pub fn slots(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_slots(&mut out);
        out
    }

    fn collect_slots(&self, out: &mut Vec<String>) {
        match self {
            TimedExpr::Num(_) | TimedExpr::Dur(_, _) => {}
            TimedExpr::Slot(name) => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            TimedExpr::Neg(e) => e.collect_slots(out),
            TimedExpr::Add(a, b)
            | TimedExpr::Sub(a, b)
            | TimedExpr::Mul(a, b)
            | TimedExpr::Div(a, b) => {
                a.collect_slots(out);
                b.collect_slots(out);
            }
        }
    }
}

/// Parse a unit-aware timed expression.
pub fn parse_timed_expr(source: &str, line: usize) -> Result<TimedExpr> {
    let mut parser = TimedParser {
        bytes: source.as_bytes(),
        pos: 0,
        line,
    };
    parser.skip_ws();
    let expr = parser.parse_additive()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(Error::at(
            line,
            format!(
                "unexpected character '{}' in duration expression",
                parser.bytes[parser.pos] as char
            ),
        ));
    }
    Ok(expr)
}

struct TimedParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    line: usize,
}

impl TimedParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ') | Some(b'\t')) {
            self.pos += 1;
        }
    }

    fn parse_additive(&mut self) -> Result<TimedExpr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    left = TimedExpr::Add(Box::new(left), Box::new(right));
                }
                Some(b'-') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    left = TimedExpr::Sub(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<TimedExpr> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = TimedExpr::Mul(Box::new(left), Box::new(right));
                }
                Some(b'/') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = TimedExpr::Div(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<TimedExpr> {
        self.skip_ws();
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                let inner = self.parse_unary()?;
                Ok(TimedExpr::Neg(Box::new(inner)))
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<TimedExpr> {
        self.skip_ws();
        match self.peek() {
            Some(b'(') => {
                self.pos += 1;
                let inner = self.parse_additive()?;
                self.skip_ws();
                if self.peek() != Some(b')') {
                    return Err(Error::at(self.line, "expected ')'"));
                }
                self.pos += 1;
                Ok(inner)
            }
            Some(b'&') => {
                self.pos += 1;
                let start = self.pos;
                while self.peek().is_some_and(crate::util::is_identifier_byte) {
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(Error::at(self.line, "expected a slot name after '&'"));
                }
                let name = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                Ok(TimedExpr::Slot(name))
            }
            Some(b'$') => Err(Error::at(
                self.line,
                "'$' introduces a variable that must be expanded before expression parsing",
            )),
            Some(c) if c.is_ascii_digit() || c == b'.' => self.parse_number(),
            Some(c) => Err(Error::at(
                self.line,
                format!(
                    "unexpected character '{}' in duration expression",
                    c as char
                ),
            )),
            None => Err(Error::at(
                self.line,
                "unexpected end of duration expression",
            )),
        }
    }

    fn parse_number(&mut self) -> Result<TimedExpr> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| Error::at(self.line, "invalid number"))?;
        let value: f64 = text
            .parse()
            .map_err(|_| Error::at(self.line, format!("invalid number '{}'", text)))?;
        match self.peek() {
            Some(b'b') => {
                self.pos += 1;
                Ok(TimedExpr::Dur(value, Unit::Beats))
            }
            Some(b's') => {
                self.pos += 1;
                Ok(TimedExpr::Dur(value, Unit::Seconds))
            }
            _ => Ok(TimedExpr::Num(value)),
        }
    }
}

/// Evaluate a timed expression for one note.
///
/// `bpm` converts beats to seconds. `resolve` maps a slot reference to its
/// value for the current note; `None` means the slot holds a rest.
pub fn eval_timed<F>(
    expr: &TimedExpr,
    line: usize,
    bpm: f64,
    resolve: &F,
) -> Result<Option<TimedValue>>
where
    F: Fn(&str) -> Option<f64>,
{
    let value = match expr {
        TimedExpr::Num(n) => TimedValue::Num(*n),
        TimedExpr::Dur(amount, unit) => TimedValue::Dur(to_seconds(*amount, *unit, bpm)),
        TimedExpr::Slot(name) => match resolve(name) {
            Some(value) => TimedValue::Num(value),
            None => return Ok(None),
        },
        TimedExpr::Neg(inner) => match eval_timed(inner, line, bpm, resolve)? {
            None => return Ok(None),
            Some(TimedValue::Num(n)) => TimedValue::Num(-n),
            Some(TimedValue::Dur(d)) => TimedValue::Dur(-d),
        },
        TimedExpr::Add(a, b) => {
            return additive(a, b, line, bpm, resolve, true);
        }
        TimedExpr::Sub(a, b) => {
            return additive(a, b, line, bpm, resolve, false);
        }
        TimedExpr::Mul(a, b) => {
            return multiply(a, b, line, bpm, resolve);
        }
        TimedExpr::Div(a, b) => {
            let left = eval_timed(a, line, bpm, resolve)?;
            let right = eval_timed(b, line, bpm, resolve)?;
            return divide(left, right, line);
        }
    };
    Ok(Some(value))
}

/// Addition and subtraction: number+number or duration+duration only.
fn additive<F>(
    a: &TimedExpr,
    b: &TimedExpr,
    line: usize,
    bpm: f64,
    resolve: &F,
    plus: bool,
) -> Result<Option<TimedValue>>
where
    F: Fn(&str) -> Option<f64>,
{
    let (Some(left), Some(right)) = (
        eval_timed(a, line, bpm, resolve)?,
        eval_timed(b, line, bpm, resolve)?,
    ) else {
        return Ok(None);
    };
    let apply = |x: f64, y: f64| if plus { x + y } else { x - y };
    match (left, right) {
        (TimedValue::Num(x), TimedValue::Num(y)) => Ok(Some(TimedValue::Num(apply(x, y)))),
        (TimedValue::Dur(x), TimedValue::Dur(y)) => Ok(Some(TimedValue::Dur(apply(x, y)))),
        _ => Err(Error::at(
            line,
            "invalid duration arithmetic: cannot mix a duration and a number with '+' or '-'",
        )),
    }
}

/// Multiplication: number*number or duration*number only.
fn multiply<F>(
    a: &TimedExpr,
    b: &TimedExpr,
    line: usize,
    bpm: f64,
    resolve: &F,
) -> Result<Option<TimedValue>>
where
    F: Fn(&str) -> Option<f64>,
{
    let (Some(left), Some(right)) = (
        eval_timed(a, line, bpm, resolve)?,
        eval_timed(b, line, bpm, resolve)?,
    ) else {
        return Ok(None);
    };
    match (left, right) {
        (TimedValue::Num(x), TimedValue::Num(y)) => Ok(Some(TimedValue::Num(x * y))),
        (TimedValue::Dur(x), TimedValue::Num(y)) => Ok(Some(TimedValue::Dur(x * y))),
        (TimedValue::Num(x), TimedValue::Dur(y)) => Ok(Some(TimedValue::Dur(x * y))),
        _ => Err(Error::at(
            line,
            "invalid duration arithmetic: a duration cannot be multiplied by a duration",
        )),
    }
}

fn divide(
    left: Option<TimedValue>,
    right: Option<TimedValue>,
    line: usize,
) -> Result<Option<TimedValue>> {
    let (Some(left), Some(right)) = (left, right) else {
        return Ok(None);
    };
    match (left, right) {
        (TimedValue::Num(x), TimedValue::Num(y)) => {
            if y == 0.0 {
                Err(Error::at(line, "division by zero"))
            } else {
                Ok(Some(TimedValue::Num(x / y)))
            }
        }
        (TimedValue::Dur(x), TimedValue::Num(y)) => {
            if y == 0.0 {
                Err(Error::at(line, "division by zero"))
            } else {
                Ok(Some(TimedValue::Dur(x / y)))
            }
        }
        _ => Err(Error::at(
            line,
            "invalid duration arithmetic: a number cannot be divided by a duration",
        )),
    }
}

fn to_seconds(amount: f64, unit: Unit, bpm: f64) -> f64 {
    match unit {
        Unit::Beats => amount * 60.0 / bpm,
        Unit::Seconds => amount,
    }
}

/// A parsed duration-with-curve value such as `0.1s:exp`.
pub fn parse_duration_curve(value: &str, line: usize) -> Result<(TimedExpr, Curve)> {
    match value.rsplit_once(':') {
        Some((duration, curve)) => Ok((
            parse_timed_expr(duration, line)?,
            Curve::parse(curve, line)?,
        )),
        None => Ok((parse_timed_expr(value, line)?, Curve::Lin)),
    }
}

// --- Source applications ---

/// The direction of a slide application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideDir {
    /// `~s<target`: reaches the target exactly at the tied note's onset.
    Arriving,
    /// `~s>target`: leaves the target at the tied note's onset.
    Departing,
}

/// A source reference in a parameter value, before the declaration is resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceApp {
    pub name: String,
    /// `Some` for a slide application: the direction and the raw target text.
    pub slide: Option<(SlideDir, String)>,
    /// An optional scalar scale factor for an envelope source.
    pub scale: Option<Expr>,
}

/// Parse a parameter value that begins with `~name`.
pub fn parse_source_app(value: &str, line: usize) -> Result<SourceApp> {
    let rest = value
        .strip_prefix('~')
        .ok_or_else(|| Error::at(line, "expected a source reference after '~'"))?;
    let name_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    if name_end == 0 {
        return Err(Error::at(line, "expected a source name after '~'"));
    }
    let name = rest[..name_end].to_string();
    let tail = &rest[name_end..];
    if let Some(target) = tail.strip_prefix('<') {
        return Ok(SourceApp {
            name,
            slide: Some((SlideDir::Arriving, target.trim().to_string())),
            scale: None,
        });
    }
    if let Some(target) = tail.strip_prefix('>') {
        return Ok(SourceApp {
            name,
            slide: Some((SlideDir::Departing, target.trim().to_string())),
            scale: None,
        });
    }
    if tail.is_empty() {
        return Ok(SourceApp {
            name,
            slide: None,
            scale: None,
        });
    }
    if let Some(scale) = tail.strip_prefix('*') {
        return Ok(SourceApp {
            name,
            slide: None,
            scale: Some(expr::parse_expr(scale, line)?),
        });
    }
    Err(Error::at(
        line,
        format!("unexpected '{}' after a source reference", tail),
    ))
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
        assert!(parse_slot_seq("|", SeqKind::Duration, 1).is_err());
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
        assert_eq!(parse_pitch("c3", 1).unwrap(), parse_pitch("C3", 1).unwrap());
        assert_eq!(
            parse_pitch("c-3", 1).unwrap(),
            parse_pitch("C-3", 1).unwrap()
        );
        assert_eq!(
            parse_pitch("g#5", 1).unwrap(),
            parse_pitch("G#5", 1).unwrap()
        );
        assert_eq!(
            parse_pitch("dB3", 1).unwrap(),
            parse_pitch("Db3", 1).unwrap()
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
        assert_eq!(parse_root("g#5", 1).unwrap(), parse_root("G#5", 1).unwrap());
        assert_eq!(parse_root("dB3", 1).unwrap(), parse_root("Db3", 1).unwrap());
        assert_eq!(parse_root("60", 1).unwrap(), 60.0);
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
        assert!(parse_step_expr("", 1).is_err());
        assert!(parse_tie_expr(".", 1).is_err());
        assert!(parse_tie_expr("0", 1).is_ok());
    }

    #[test]
    fn frequencies() {
        assert!((midi_to_freq(69.0) - 440.0).abs() < 1e-9);
        assert!((midi_to_freq(60.0) - 261.6255653005986).abs() < 1e-6);
    }

    fn eval(source: &str, bpm: f64) -> TimedValue {
        let expr = parse_timed_expr(source, 1).unwrap();
        eval_timed(&expr, 1, bpm, &|_| None).unwrap().unwrap()
    }

    #[test]
    fn timed_literals_and_arithmetic() {
        assert_eq!(eval("1b", 120.0), TimedValue::Dur(0.5));
        assert_eq!(eval("0.25s", 120.0), TimedValue::Dur(0.25));
        assert_eq!(eval("1b*2", 120.0), TimedValue::Dur(1.0));
        assert_eq!(eval("2*1b", 120.0), TimedValue::Dur(1.0));
        assert_eq!(eval("1b/2", 120.0), TimedValue::Dur(0.25));
        assert_eq!(eval("1b+1s", 120.0), TimedValue::Dur(1.5));
        assert_eq!(eval("1s-1b", 120.0), TimedValue::Dur(0.5));
        assert_eq!(eval("1+2", 120.0), TimedValue::Num(3.0));
        assert_eq!(eval("(1+1)*1s", 120.0), TimedValue::Dur(2.0));
    }

    #[test]
    fn timed_arithmetic_rejects_mixed_types() {
        let expr = parse_timed_expr("1b*1b", 1).unwrap();
        assert!(eval_timed(&expr, 1, 120.0, &|_| None).is_err());
        let expr = parse_timed_expr("1/1b", 1).unwrap();
        assert!(eval_timed(&expr, 1, 120.0, &|_| None).is_err());
    }

    #[test]
    fn timed_slots_scale_durations() {
        let expr = parse_timed_expr("1b*&f", 1).unwrap();
        assert_eq!(expr.slots(), vec!["f"]);
        let value = eval_timed(&expr, 1, 120.0, &|_| Some(2.0)).unwrap();
        assert_eq!(value, Some(TimedValue::Dur(1.0)));
    }

    #[test]
    fn duration_curve_suffixes() {
        let (expr, curve) = parse_duration_curve("0.1s:exp", 1).unwrap();
        assert_eq!(curve, Curve::Exp);
        assert_eq!(
            eval_timed(&expr, 1, 120.0, &|_| None).unwrap(),
            Some(TimedValue::Dur(0.1))
        );
        let (_, curve) = parse_duration_curve("0.1s", 1).unwrap();
        assert_eq!(curve, Curve::Lin);
        assert!(parse_duration_curve("0.1s:bounce", 1).is_err());
    }

    #[test]
    fn source_applications() {
        let env = parse_source_app("~env", 1).unwrap();
        assert_eq!(env.name, "env");
        assert!(env.slide.is_none());
        assert!(env.scale.is_none());

        let scaled = parse_source_app("~env*0.5", 1).unwrap();
        assert!(scaled.scale.is_some());

        let arriving = parse_source_app("~s<C4", 1).unwrap();
        assert_eq!(arriving.slide, Some((SlideDir::Arriving, "C4".to_string())));

        let compound = parse_source_app("~s<(&pitch+8)", 1).unwrap();
        assert_eq!(
            compound.slide,
            Some((SlideDir::Arriving, "(&pitch+8)".to_string()))
        );

        let departing = parse_source_app("~s>0.5", 1).unwrap();
        assert_eq!(
            departing.slide,
            Some((SlideDir::Departing, "0.5".to_string()))
        );

        assert!(parse_source_app("~", 1).is_err());
        assert!(parse_source_app("~env+1", 1).is_err());
    }
}
