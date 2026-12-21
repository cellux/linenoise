//! Parameter-specific parsers for `pitch`, `amp`, `dur`, `step`, and signals.
//!
//! A slot string is interpreted differently depending on the parameter that
//! references it: for `pitch` each character is a base-36 semitone offset
//! (with `.` meaning a rest), while for `amp` each character is a base-36
//! amplitude (`0` -> 0.0, `z` -> 1.0, `.` -> 0.0). A duration-bearing
//! parameter uses the numeric base-36 mapping and rejects `.`.
//!
//! Durations are typed values with a `b` (beats), `s` (seconds), or `ms`
//! (milliseconds) unit. A timed expression supports tight `N/D<unit>` fraction
//! literals (`1/8b`, `5/2ms`), postfix units on parenthesized expressions
//! (`(1+2)b`), duration/number multiplication and division, duration addition
//! and subtraction, `dur / dur -> number`, and slot references that make the
//! result per-note. `dur` and `step` are the parameters that consume them.

use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::signal::Curve;
use crate::util::{base36_value, scan_identifier};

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
    /// Numeric base-36 digits (`0`..`z` map to `0`..`35`) for DSP parameters:
    /// note literals are never recognized and `.` is rejected.
    Numeric,
}

/// One step value inside a [`SlotSeq`].
#[derive(Debug, Clone, PartialEq)]
pub enum SlotValue {
    /// A plain scalar: a compact base-36 digit or a plain number token.
    Scalar(f64),
    /// A typed duration literal (only from an array slot token).
    Dur(f64, Unit),
    /// A polyphonic chord of semitone offsets or scale degrees.
    Chord(Vec<f64>),
}

impl SlotValue {
    /// The value as a plain scalar, or `None` for typed/voiced values.
    pub fn as_scalar(&self) -> Option<f64> {
        match self {
            SlotValue::Scalar(value) => Some(*value),
            SlotValue::Dur(_, _) | SlotValue::Chord(_) => None,
        }
    }
}

/// A slot value parsed as a per-step sequence.
///
/// Each step carries a resolved value (`None` is a rest for the rest-capable
/// kinds) and a `sustain` flag marking a `-` hold. A sustained step already
/// stores the value it continues, so [`SlotSeq::at`] needs no extra lookup.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotSeq {
    values: Vec<Option<SlotValue>>,
    sustains: Vec<bool>,
    cycling: bool,
}

impl SlotSeq {
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    fn index_at(&self, step: usize) -> usize {
        if self.cycling {
            step % self.values.len()
        } else {
            step.min(self.values.len() - 1)
        }
    }

    /// The raw value for `step`, applying cycling or final-value holding.
    pub fn value_at(&self, step: usize) -> Option<&SlotValue> {
        self.values[self.index_at(step)].as_ref()
    }

    /// Scalar value for `step`.
    ///
    /// Typed durations and chords yield `None`, which callers that handle
    /// them (durations, polyphony) intercept via [`SlotSeq::value_at`].
    pub fn at(&self, step: usize) -> Option<f64> {
        self.value_at(step).and_then(SlotValue::as_scalar)
    }

    /// True when `step` holds the previous value with a `-` sustain (including
    /// a held final step in a non-cycling slot).
    pub fn is_sustain(&self, step: usize) -> bool {
        self.sustains[self.index_at(step)]
    }

    /// True when any step holds a polyphonic chord.
    pub fn has_chord(&self) -> bool {
        self.values
            .iter()
            .any(|value| matches!(value, Some(SlotValue::Chord(_))))
    }

    /// Convert typed beat/ms duration steps to plain seconds at `bpm`.
    ///
    /// Used to feed DSP duration mods, whose scalar track evaluator reads
    /// plain numbers; scalar steps are already seconds and pass through.
    pub fn durations_to_seconds(mut self, bpm: f64) -> SlotSeq {
        for value in self.values.iter_mut() {
            if let Some(SlotValue::Dur(amount, unit)) = value {
                *value = Some(SlotValue::Scalar(to_seconds(*amount, *unit, bpm)));
            }
        }
        self
    }
}

/// Parse a slot value into a sequence.
///
/// Compact slots ignore whitespace and single `|` barlines anywhere. A raw
/// `||` at the very end marks the sequence as non-cycling (the final value is
/// held instead of wrapping); a `||` anywhere else is an error, as is a run of
/// three or more barlines. A `-` sustains the previous step's value.
pub fn parse_slot_seq(value: &str, kind: SeqKind, line: usize) -> Result<SlotSeq> {
    let trimmed = value.trim_matches(|c| c == ' ' || c == '\t');
    if trimmed.starts_with('[') {
        return parse_array_slot(trimmed, kind, line);
    }
    // Raw `||` detection happens before whitespace stripping so separated
    // single barlines (`| 0 1 | | 2 |`) never collapse into `||`.
    let bytes = trimmed.as_bytes();
    let mut cycling = true;
    let mut end = bytes.len();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'|' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'|' {
                i += 1;
            }
            let run = i - start;
            if run >= 3 {
                return Err(Error::at(
                    line,
                    format!("invalid barline '{}' in slot value", &trimmed[start..i]),
                ));
            }
            if run == 2 {
                if i != bytes.len() {
                    return Err(Error::at(
                        line,
                        "'||' is only allowed at the end of a slot value",
                    ));
                }
                end = start;
                cycling = false;
            }
        } else {
            i += 1;
        }
    }
    let body = &trimmed[..end];
    let mut values: Vec<Option<SlotValue>> = Vec::new();
    let mut sustains: Vec<bool> = Vec::new();
    for c in body.chars() {
        match c {
            ' ' | '\t' | '|' => continue,
            '-' => {
                let Some(previous) = values.last().cloned() else {
                    return Err(Error::at(line, "'-' cannot appear at the start of a slot"));
                };
                if previous.is_none() {
                    return Err(Error::at(line, "'-' cannot follow a rest"));
                }
                values.push(previous);
                sustains.push(true);
            }
            '.' => {
                values.push(match kind {
                    SeqKind::Pitch | SeqKind::Degree | SeqKind::Transpose => None,
                    SeqKind::Amp => Some(SlotValue::Scalar(0.0)),
                    SeqKind::Duration => {
                        return Err(Error::at(line, "'.' is not a valid duration value"))
                    }
                    SeqKind::Numeric => {
                        return Err(Error::at(line, "'.' is not a valid numeric value"))
                    }
                });
                sustains.push(false);
            }
            c => {
                let Some(digit) = base36_value(c) else {
                    return Err(Error::at(
                        line,
                        format!("invalid character '{}' in slot value", c),
                    ));
                };
                values.push(Some(SlotValue::Scalar(match kind {
                    SeqKind::Amp => digit as f64 / 35.0,
                    _ => digit as f64,
                })));
                sustains.push(false);
            }
        }
    }
    if values.is_empty() {
        return Err(Error::at(line, "slot value is empty"));
    }
    Ok(SlotSeq {
        values,
        sustains,
        cycling,
    })
}

/// What a single array-slot token parses to.
enum ParsedToken {
    Rest,
    Sustain,
    Value(SlotValue),
}

/// Parse an array (multi-token) slot whose trimmed value starts with `[`.
///
/// The token grammar is per-[`SeqKind`] and accepts plain literals only: no
/// compound arithmetic and no slot references. `||` inside the brackets is
/// allowed only as the final token, and `||` after `]` is the alternative
/// spelling; both mark the slot non-cycling.
fn parse_array_slot(trimmed: &str, kind: SeqKind, line: usize) -> Result<SlotSeq> {
    let close = trimmed
        .find(']')
        .ok_or_else(|| Error::at(line, "unclosed '[' in slot value"))?;
    let inner = &trimmed[1..close];
    if inner.contains('[') {
        return Err(Error::at(line, "unexpected '[' in slot value"));
    }
    if inner.contains(']') {
        return Err(Error::at(line, "unexpected ']' in slot value"));
    }
    let tail = trimmed[close + 1..].trim_matches(|c| c == ' ' || c == '\t');
    let mut cycling = match tail {
        "" => true,
        "||" => false,
        _ => return Err(Error::at(line, "unexpected text after ']' in slot value")),
    };

    // Inspect raw `|` runs inside the brackets before whitespace splitting.
    let bytes = inner.as_bytes();
    let mut body_end = bytes.len();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'|' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'|' {
                i += 1;
            }
            let run = i - start;
            if run >= 3 {
                return Err(Error::at(
                    line,
                    format!("invalid barline '{}' in slot value", &inner[start..i]),
                ));
            }
            if run == 2 {
                if inner[i..]
                    .trim_matches(|c| c == ' ' || c == '\t')
                    .is_empty()
                {
                    if !cycling {
                        return Err(Error::at(
                            line,
                            "'||' is only allowed at the end of a slot value",
                        ));
                    }
                    cycling = false;
                    body_end = start;
                } else {
                    return Err(Error::at(
                        line,
                        "'||' is only allowed at the end of a slot value",
                    ));
                }
            }
        } else {
            i += 1;
        }
    }

    let body = &inner[..body_end];
    let mut values: Vec<Option<SlotValue>> = Vec::new();
    let mut sustains: Vec<bool> = Vec::new();
    for token in body.split_whitespace() {
        if token == "|" {
            continue;
        }
        match parse_array_token(token, kind, line)? {
            ParsedToken::Rest => {
                values.push(None);
                sustains.push(false);
            }
            ParsedToken::Sustain => {
                let Some(previous) = values.last().cloned() else {
                    return Err(Error::at(line, "'-' cannot appear at the start of a slot"));
                };
                if previous.is_none() {
                    return Err(Error::at(line, "'-' cannot follow a rest"));
                }
                values.push(previous);
                sustains.push(true);
            }
            ParsedToken::Value(value) => {
                values.push(Some(value));
                sustains.push(false);
            }
        }
    }
    if values.is_empty() {
        return Err(Error::at(line, "slot value is empty"));
    }
    Ok(SlotSeq {
        values,
        sustains,
        cycling,
    })
}

/// Parse one array-slot token according to `kind`.
fn parse_array_token(token: &str, kind: SeqKind, line: usize) -> Result<ParsedToken> {
    if token == "." {
        return match kind {
            SeqKind::Pitch | SeqKind::Degree | SeqKind::Transpose => Ok(ParsedToken::Rest),
            SeqKind::Amp => Ok(ParsedToken::Value(SlotValue::Scalar(0.0))),
            SeqKind::Duration => Err(Error::at(line, "'.' is not a valid duration value")),
            SeqKind::Numeric => Err(Error::at(line, "'.' is not a valid numeric value")),
        };
    }
    if token == "-" {
        return Ok(ParsedToken::Sustain);
    }
    match kind {
        SeqKind::Pitch => {
            let values = if token.contains(',') {
                let mut values = Vec::new();
                for element in token.split(',') {
                    values.extend(parse_pitch_element(element, line)?);
                }
                values
            } else {
                parse_pitch_element(token, line)?
            };
            if values.len() == 1 {
                Ok(ParsedToken::Value(SlotValue::Scalar(values[0])))
            } else {
                Ok(ParsedToken::Value(SlotValue::Chord(values)))
            }
        }
        SeqKind::Degree => {
            if token.contains(',') {
                let mut values = Vec::new();
                for element in token.split(',') {
                    let Some(value) = strict_number(element) else {
                        return Err(Error::at(
                            line,
                            format!("invalid chord degree '{}'", element),
                        ));
                    };
                    values.push(value);
                }
                Ok(ParsedToken::Value(SlotValue::Chord(values)))
            } else {
                let Some(value) = strict_number(token) else {
                    return Err(Error::at(
                        line,
                        format!("invalid numeric token '{}'", token),
                    ));
                };
                Ok(ParsedToken::Value(SlotValue::Scalar(value)))
            }
        }
        SeqKind::Transpose | SeqKind::Numeric => {
            let Some(value) = strict_number(token) else {
                return Err(Error::at(
                    line,
                    format!("invalid numeric token '{}'", token),
                ));
            };
            Ok(ParsedToken::Value(SlotValue::Scalar(value)))
        }
        SeqKind::Amp => {
            let Some(value) = strict_number(token) else {
                return Err(Error::at(line, format!("invalid amp token '{}'", token)));
            };
            if !(value.is_finite() && value >= 0.0) {
                return Err(Error::at(line, "amp values must be non-negative"));
            }
            Ok(ParsedToken::Value(SlotValue::Scalar(value)))
        }
        SeqKind::Duration => {
            if let Some(value) = strict_number(token) {
                return Ok(ParsedToken::Value(SlotValue::Scalar(value)));
            }
            match parse_timed_expr(token, line)? {
                TimedExpr::Dur(amount, unit) => {
                    Ok(ParsedToken::Value(SlotValue::Dur(amount, unit)))
                }
                _ => Err(Error::at(
                    line,
                    format!("invalid duration token '{}'", token),
                )),
            }
        }
    }
}

/// Parse one pitch chord element: a note literal, a named chord, or a signed
/// number. A named chord expands to several absolute MIDI values.
fn parse_pitch_element(element: &str, line: usize) -> Result<Vec<f64>> {
    if element.is_empty() {
        return Err(Error::at(line, "empty chord element"));
    }
    if let Some(values) = crate::chord::try_parse_named_chord(element, line)? {
        return Ok(values);
    }
    if let Some(value) = strict_number(element) {
        return Ok(vec![value]);
    }
    let bytes = element.as_bytes();
    if let Some((midi, len)) = try_parse_note_literal(bytes, 0, line)? {
        if len == bytes.len() {
            return Ok(vec![midi]);
        }
    }
    Err(Error::at(
        line,
        format!("invalid pitch token '{}'", element),
    ))
}

/// Parse a strict signed decimal literal (no exponent, `inf`, or `nan`),
/// optionally followed by a case-insensitive `db` suffix.
fn strict_number(token: &str) -> Option<f64> {
    let bytes = token.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        i += 1;
    }
    let mut digits = 0;
    while matches!(bytes.get(i), Some(c) if c.is_ascii_digit()) {
        i += 1;
        digits += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while matches!(bytes.get(i), Some(c) if c.is_ascii_digit()) {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let value = token[..i].parse::<f64>().ok().filter(|v| v.is_finite())?;
    if i == bytes.len() {
        return Some(value);
    }
    if i + 2 == bytes.len() && scan_db_unit(bytes, i) == Some(2) {
        return Some(10f64.powf(value / 20.0)).filter(|v| v.is_finite());
    }
    None
}

/// Parse a note literal beginning at `pos`.
///
/// A note literal is a case-insensitive letter `A`-`G`, an optional accidental
/// (`#`, `b`, or `B`), an optional `-` separator alias (`C-4` equals `C4`),
/// and one or more ASCII digits for the octave. The MIDI value is
/// `(octave + 1) * 12 + pitch_class`. Returns the value and the position after
/// the literal, or `None` when `pos` does not start with a note letter.
///
/// A note letter that is not followed by a valid octave is an error rather than
/// `None`, so `C` and `C#` are rejected instead of silently parsed as something
/// else.
pub fn try_parse_note_literal(
    bytes: &[u8],
    mut pos: usize,
    line: usize,
) -> Result<Option<(f64, usize)>> {
    let Some(&first) = bytes.get(pos) else {
        return Ok(None);
    };
    let first = first.to_ascii_uppercase();
    if !(b'A'..=b'G').contains(&first) {
        return Ok(None);
    }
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
    let octave: i64 = std::str::from_utf8(&bytes[octave_start..pos])
        .expect("ascii digits")
        .parse()
        .map_err(|_| Error::at(line, "invalid octave number"))?;
    let midi = ((octave + 1) * 12 + pitch_class as i64) as f64;
    Ok(Some((midi, pos)))
}

/// Parse a complete absolute pitch base for a `root` setting.
///
/// Accepts a complete note name or an unsigned MIDI integer. The result is not
/// range-clamped.
pub fn parse_root(value: &str, line: usize) -> Result<f64> {
    let bytes = value.as_bytes();
    if let Some((midi, len)) = try_parse_note_literal(bytes, 0, line)? {
        if len == bytes.len() {
            return Ok(midi);
        }
        return Err(Error::at(
            line,
            "root must be a complete note name or MIDI note number",
        ));
    }
    if !bytes.is_empty() && bytes.iter().all(|byte| byte.is_ascii_digit()) {
        return value
            .parse::<i64>()
            .map(|midi| midi as f64)
            .map_err(|_| Error::at(line, "invalid MIDI note number"));
    }
    Err(Error::at(
        line,
        "root must be a complete note name or MIDI note number",
    ))
}

/// Parse a `tie` value: a numeric base-36 expression. `.` is invalid because
/// tie is boolean data rather than a rest-capable parameter.
pub fn parse_tie_expr(value: &str, line: usize) -> Result<Expr> {
    if value == "." {
        return Err(Error::at(line, "'.' is not a valid tie value"));
    }
    expr::parse_expr(value, line)
}

// --- Typed durations ---

/// The unit of a duration value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Beats,
    Seconds,
    /// Milliseconds (`ms`), always converted as `amount * 0.001` seconds.
    Milliseconds,
}

/// Scan a duration unit (`ms`, `s`, or `b`) at `pos`.
///
/// A unit only matches when the byte immediately after it is not an
/// identifier or numeric continuation byte (`[A-Za-z0-9_]` or `.`), so `10msx`,
/// `10m`, `5s1`, and `1/8b.5` do not match. Returns the unit and the number of
/// bytes it occupies.
pub(crate) fn scan_duration_unit(bytes: &[u8], pos: usize) -> Option<(Unit, usize)> {
    let (unit, len) = match bytes.get(pos)? {
        b'm' if bytes.get(pos + 1) == Some(&b's') => (Unit::Milliseconds, 2),
        b's' => (Unit::Seconds, 1),
        b'b' => (Unit::Beats, 1),
        _ => return None,
    };
    if let Some(&c) = bytes.get(pos + len) {
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' {
            return None;
        }
    }
    Some((unit, len))
}

/// Scan a case-insensitive `db` suffix at `pos`.
///
/// The suffix only matches when the byte immediately after it is not an
/// identifier or numeric continuation byte (`[A-Za-z0-9_]` or `.`), so `6dba`,
/// `6db2`, `6db_x`, and `6db.5` do not match. Returns the number of bytes it
/// occupies (`2`) on match.
pub(crate) fn scan_db_unit(bytes: &[u8], pos: usize) -> Option<usize> {
    if pos + 2 > bytes.len() {
        return None;
    }
    if !bytes[pos].eq_ignore_ascii_case(&b'd') || !bytes[pos + 1].eq_ignore_ascii_case(&b'b') {
        return None;
    }
    if let Some(&c) = bytes.get(pos + 2) {
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' {
            return None;
        }
    }
    Some(2)
}

/// Convert a decibel value to a linear amplitude via `10^(db / 20)`, rejecting
/// non-finite inputs and overflowing results.
pub(crate) fn db_to_linear(db: f64, line: usize) -> Result<f64> {
    if !db.is_finite() {
        return Err(Error::at(line, "dB value must be finite"));
    }
    let lin = 10f64.powf(db / 20.0);
    if !lin.is_finite() {
        return Err(Error::at(line, "dB value overflows finite range"));
    }
    Ok(lin)
}

/// Convert a duration `amount` in `unit` to seconds at `bpm`.
pub(crate) fn to_seconds(amount: f64, unit: Unit, bpm: f64) -> f64 {
    match unit {
        Unit::Beats => amount * 60.0 / bpm,
        Unit::Seconds => amount,
        Unit::Milliseconds => amount * 0.001,
    }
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
/// division, `dur / dur -> number`, and duration addition and subtraction are
/// typed; `dur * dur` and `num / dur` are rejected. `N/D<unit>` literals fold
/// into `Dur`; `(expr)<unit>` is `ApplyUnit`; and `left / N<unit>` is
/// `DivDurLit`, whose result is a `Dur` for a numeric `left` and a dimensionless
/// number for a duration `left`.
#[derive(Debug, Clone, PartialEq)]
pub enum TimedExpr {
    Num(f64),
    Dur(f64, Unit),
    Slot(String),
    ApplyUnit(Box<TimedExpr>, Unit),
    DivDurLit(Box<TimedExpr>, f64, Unit),
    /// A postfix `(expr)db` gain conversion.
    Db(Box<TimedExpr>),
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
            TimedExpr::ApplyUnit(inner, _) | TimedExpr::DivDurLit(inner, _, _) => {
                inner.collect_slots(out)
            }
            TimedExpr::Db(inner) => inner.collect_slots(out),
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
                    self.skip_ws();
                    if let Some((denom, unit, consumed)) = self.try_parse_bare_dur_literal() {
                        if denom == 0.0 {
                            return Err(Error::at(self.line, "division by zero"));
                        }
                        self.pos += consumed;
                        left = TimedExpr::DivDurLit(Box::new(left), denom, unit);
                    } else {
                        let right = self.parse_unary()?;
                        left = TimedExpr::Div(Box::new(left), Box::new(right));
                    }
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<TimedExpr> {
        self.skip_ws();
        match self.peek() {
            Some(sign @ (b'+' | b'-')) => {
                let sign_value = if sign == b'-' { -1.0 } else { 1.0 };
                if let Some(expr) = self.try_signed_db(sign_value)? {
                    return Ok(expr);
                }
                self.pos += 1;
                if sign == b'-' {
                    let inner = self.parse_unary()?;
                    Ok(TimedExpr::Neg(Box::new(inner)))
                } else {
                    self.parse_unary()
                }
            }
            _ => self.parse_primary(),
        }
    }

    /// Try to parse a signed `<digits>db` literal immediately after the sign.
    /// On any miss the position is left at the sign for ordinary unary
    /// handling.
    fn try_signed_db(&mut self, sign: f64) -> Result<Option<TimedExpr>> {
        let num_start = self.pos + 1;
        if !matches!(self.bytes.get(num_start), Some(c) if c.is_ascii_digit() || *c == b'.') {
            return Ok(None);
        }
        let saved = self.pos;
        self.pos = num_start;
        let value = match self.scan_number() {
            Ok(value) => value,
            Err(_) => {
                self.pos = saved;
                return Ok(None);
            }
        };
        if scan_db_unit(self.bytes, self.pos) != Some(2) {
            self.pos = saved;
            return Ok(None);
        }
        self.pos += 2;
        Ok(Some(TimedExpr::Num(db_to_linear(sign * value, self.line)?)))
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
                // A postfix unit binds directly to the closing `)` with no
                // intervening whitespace. `db` wins over an explicit duration
                // unit only when a duration unit does not match first.
                if let Some((unit, consumed)) = scan_duration_unit(self.bytes, self.pos) {
                    self.pos += consumed;
                    return Ok(TimedExpr::ApplyUnit(Box::new(inner), unit));
                }
                if scan_db_unit(self.bytes, self.pos) == Some(2) {
                    self.pos += 2;
                    return Ok(TimedExpr::Db(Box::new(inner)));
                }
                if matches!(self.peek(), Some(c) if c.is_ascii_alphabetic()) {
                    return Err(Error::at(self.line, "invalid duration unit after ')'"));
                }
                Ok(inner)
            }
            Some(b'&') => {
                self.pos += 1;
                let start = self.pos;
                let end = scan_identifier(self.bytes, start)
                    .ok_or_else(|| Error::at(self.line, "expected a slot name after '&'"))?;
                self.pos = end;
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
        let value = self.scan_number()?;
        if let Some((unit, consumed)) = scan_duration_unit(self.bytes, self.pos) {
            self.pos += consumed;
            return Ok(TimedExpr::Dur(value, unit));
        }
        if scan_db_unit(self.bytes, self.pos) == Some(2) {
            self.pos += 2;
            return Ok(TimedExpr::Num(db_to_linear(value, self.line)?));
        }
        if matches!(self.peek(), Some(c) if c.is_ascii_alphabetic()) {
            return Err(Error::at(self.line, "invalid duration unit after number"));
        }
        // A tight `N/D<unit>` fraction is a single duration primary. On any
        // miss (no denominator, no unit, or a bad unit) backtrack so ordinary
        // left-associative division handles the `/`.
        if self.peek() == Some(b'/') {
            let slash = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == b'.') {
                if let Ok(denom) = self.scan_number() {
                    if let Some((unit, consumed)) = scan_duration_unit(self.bytes, self.pos) {
                        if denom == 0.0 {
                            return Err(Error::at(self.line, "division by zero"));
                        }
                        self.pos += consumed;
                        return Ok(TimedExpr::Dur(value / denom, unit));
                    }
                }
            }
            self.pos = slash;
        }
        Ok(TimedExpr::Num(value))
    }

    /// Scan an unsigned numeric literal (integer or decimal) and advance.
    fn scan_number(&mut self) -> Result<f64> {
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
        text.parse::<f64>()
            .map_err(|_| Error::at(self.line, format!("invalid number '{}'", text)))
    }

    /// Try to parse an unparenthesized `N<unit>` literal at the current
    /// position (used for `left / N<unit>`). On any miss the position is
    /// restored and `None` is returned.
    fn try_parse_bare_dur_literal(&mut self) -> Option<(f64, Unit, usize)> {
        match self.peek() {
            Some(c) if c.is_ascii_digit() || c == b'.' => {}
            _ => return None,
        }
        let saved = self.pos;
        match self.scan_number() {
            Ok(denom) => match scan_duration_unit(self.bytes, self.pos) {
                Some((unit, consumed)) => Some((denom, unit, consumed)),
                None => {
                    self.pos = saved;
                    None
                }
            },
            Err(_) => {
                self.pos = saved;
                None
            }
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
    F: Fn(&str) -> Option<TimedValue>,
{
    let value = match expr {
        TimedExpr::Num(n) => TimedValue::Num(*n),
        TimedExpr::Dur(amount, unit) => TimedValue::Dur(to_seconds(*amount, *unit, bpm)),
        TimedExpr::Slot(name) => match resolve(name) {
            Some(value) => value,
            None => return Ok(None),
        },
        TimedExpr::ApplyUnit(inner, unit) => {
            return match eval_timed(inner, line, bpm, resolve)? {
                None => Ok(None),
                Some(TimedValue::Num(n)) => Ok(Some(TimedValue::Dur(to_seconds(n, *unit, bpm)))),
                Some(TimedValue::Dur(_)) => Err(Error::at(
                    line,
                    "invalid duration arithmetic: cannot apply a unit to a duration",
                )),
            };
        }
        TimedExpr::DivDurLit(inner, denom, unit) => {
            if *denom == 0.0 {
                return Err(Error::at(line, "division by zero"));
            }
            return match eval_timed(inner, line, bpm, resolve)? {
                None => Ok(None),
                Some(TimedValue::Num(x)) => {
                    Ok(Some(TimedValue::Dur(to_seconds(x / *denom, *unit, bpm))))
                }
                Some(TimedValue::Dur(d)) => {
                    let rhs = to_seconds(*denom, *unit, bpm);
                    if rhs == 0.0 {
                        Err(Error::at(line, "division by zero"))
                    } else {
                        Ok(Some(TimedValue::Num(d / rhs)))
                    }
                }
            };
        }
        TimedExpr::Db(inner) => {
            return match eval_timed(inner, line, bpm, resolve)? {
                None => Ok(None),
                Some(TimedValue::Num(n)) => {
                    db_to_linear(n, line).map(|lin| Some(TimedValue::Num(lin)))
                }
                Some(TimedValue::Dur(_)) => Err(Error::at(
                    line,
                    "invalid duration arithmetic: cannot apply 'db' to a duration",
                )),
            };
        }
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
    F: Fn(&str) -> Option<TimedValue>,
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
    F: Fn(&str) -> Option<TimedValue>,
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
        (TimedValue::Dur(x), TimedValue::Dur(y)) => {
            if y == 0.0 {
                Err(Error::at(line, "division by zero"))
            } else {
                Ok(Some(TimedValue::Num(x / y)))
            }
        }
        _ => Err(Error::at(
            line,
            "invalid duration arithmetic: a number cannot be divided by a duration",
        )),
    }
}

/// Parse a `hz`-suffixed frequency into a slot-free scalar expression.
///
/// After textual variable expansion, a single trailing lowercase `hz` is
/// stripped and the remainder is parsed as an ordinary [`Expr`]. `&` slot
/// references and `~` signals are rejected; the caller evaluates the result
/// with no slots in scope.
pub fn parse_hz(source: &str, line: usize) -> Result<Expr> {
    let text = source.strip_suffix("hz").unwrap_or(source);
    if text.is_empty() {
        return Err(Error::at(line, "expected a frequency before 'hz'"));
    }
    let expr = expr::parse_expr(text, line)?;
    if !expr.slots().is_empty() {
        return Err(Error::at(
            line,
            "'&' slots are not allowed in an 'hz' frequency expression",
        ));
    }
    Ok(expr)
}

/// Parse a duration to seconds using the unified duration grammar
/// (`N/D<unit>`, `(expr)<unit>`, and typed arithmetic). `source` must already
/// be variable-expanded.
pub fn parse_duration_seconds(source: &str, line: usize, bpm: f64) -> Result<f64> {
    let expr = parse_timed_expr(source, line)?;
    if !expr.slots().is_empty() {
        return Err(Error::at(line, "a duration cannot reference a sequence"));
    }
    match eval_timed(&expr, line, bpm, &|_| None)? {
        Some(TimedValue::Dur(seconds)) => Ok(seconds),
        Some(TimedValue::Num(_)) => Err(Error::at(
            line,
            "duration must have a 'b', 's', or 'ms' unit",
        )),
        None => Err(Error::at(line, "a duration must not be a rest")),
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

        let s = parse_slot_seq("0z||", SeqKind::Amp, 1).unwrap();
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
    fn barlines_and_whitespace_are_ignored() {
        for source in ["0123", "| 0 1 2 3 |", "0|1|2|3", "| 0 1 | | 2 3 |"] {
            let s = parse_slot_seq(source, SeqKind::Pitch, 1).unwrap();
            assert_eq!(s.len(), 4, "{source}");
            assert_eq!(
                (0..4).map(|i| s.at(i)).collect::<Vec<_>>(),
                vec![Some(0.0), Some(1.0), Some(2.0), Some(3.0)],
                "{source}"
            );
            // Separated single pipes never collapse into `||`: still cycling.
            assert_eq!(s.at(4), Some(0.0), "{source}");
            assert!(!s.is_sustain(0), "{source}");
        }
        // Trailing whitespace does not create a raw `||`.
        let s = parse_slot_seq("0 1 | |  ", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(2), Some(0.0));
    }

    #[test]
    fn double_barline_holds_and_is_only_allowed_at_the_end() {
        let s = parse_slot_seq("0123||", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(3), Some(3.0));
        assert_eq!(s.at(9), Some(3.0)); // holds
        let s = parse_slot_seq("0123 ||", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(9), Some(3.0));
        let s = parse_slot_seq("0123||   ", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(9), Some(3.0));

        for source in ["||0123", "01||23"] {
            let err = parse_slot_seq(source, SeqKind::Pitch, 3).unwrap_err();
            assert_eq!(err.line, Some(3), "{source}");
        }
        assert!(parse_slot_seq("01|||23", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("0123|||", SeqKind::Pitch, 1).is_err());
        // A run of three or more is an explicit barline error.
        assert!(parse_slot_seq("0|1|2|||", SeqKind::Pitch, 1).is_err());
    }

    #[test]
    fn empty_slots_are_rejected() {
        for source in ["", "|", "| |", "||", "   ", "| ||"] {
            assert!(
                parse_slot_seq(source, SeqKind::Pitch, 1).is_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn sustain_repeats_the_previous_step() {
        let s = parse_slot_seq("4-76", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(0), Some(4.0));
        assert_eq!(s.at(1), Some(4.0));
        assert_eq!(s.at(2), Some(7.0));
        assert_eq!(s.at(3), Some(6.0));
        assert!(s.is_sustain(1));
        assert!(!s.is_sustain(0));
        assert!(!s.is_sustain(2));

        // Chains carry the first value forward.
        let s = parse_slot_seq("4---", SeqKind::Pitch, 1).unwrap();
        assert_eq!(
            (0..4).map(|i| s.at(i)).collect::<Vec<_>>(),
            vec![Some(4.0); 4]
        );
        assert!((1..4).all(|i| s.is_sustain(i)));

        // Amp sustains carry the resolved linear amplitude.
        let s = parse_slot_seq("z-", SeqKind::Amp, 1).unwrap();
        assert_eq!(s.at(1), Some(1.0));
        // Duration and numeric slots accept `-` too, without note semantics.
        let s = parse_slot_seq("12-3", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.at(2), Some(2.0));
        assert!(s.is_sustain(2));
        let s = parse_slot_seq("12-3", SeqKind::Numeric, 1).unwrap();
        assert_eq!(s.at(2), Some(2.0));

        // Non-cycling final sustain keeps holding, flag included.
        let s = parse_slot_seq("0-||", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(9), Some(0.0));
        assert!(s.is_sustain(9));
    }

    #[test]
    fn array_slots_parse_plain_tokens() {
        let s = parse_slot_seq("[0 1 2 3]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.len(), 4);
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(3), Some(3.0));
        assert_eq!(s.at(4), Some(0.0)); // cycles

        // Rests become `None`, `-` sustains the previous step.
        let s = parse_slot_seq("[0 . 2 - 4]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(1), None);
        assert_eq!(s.at(3), Some(2.0));
        assert!(s.is_sustain(3));

        // Amp tokens are direct linear amplitudes, not base-36 halved values.
        let s = parse_slot_seq("[0.5 1 0]", SeqKind::Amp, 1).unwrap();
        assert_eq!(s.at(0), Some(0.5));
        assert_eq!(s.at(1), Some(1.0));

        let s = parse_slot_seq("[-1 +2 0.5]", SeqKind::Transpose, 1).unwrap();
        assert_eq!(s.at(0), Some(-1.0));
        assert_eq!(s.at(1), Some(2.0));
        assert_eq!(s.at(2), Some(0.5));

        let s = parse_slot_seq("[-1 0 3.5 11]", SeqKind::Degree, 1).unwrap();
        assert_eq!(s.at(2), Some(3.5));

        let s = parse_slot_seq("[D2 . F#2 Ab2]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.at(0), Some(38.0));
        assert_eq!(s.at(2), Some(42.0));
        assert_eq!(s.at(3), Some(44.0));

        // Standalone `|` tokens are ignored visual barlines.
        let s = parse_slot_seq("[0 1 | 2 3]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(s.len(), 4);
    }

    #[test]
    fn array_duration_slots_are_typed() {
        let s = parse_slot_seq("[1/8b 1/4b 250ms 1.5s 2]", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.value_at(0), Some(&SlotValue::Dur(0.125, Unit::Beats)));
        assert_eq!(s.value_at(1), Some(&SlotValue::Dur(0.25, Unit::Beats)));
        assert_eq!(
            s.value_at(2),
            Some(&SlotValue::Dur(250.0, Unit::Milliseconds))
        );
        assert_eq!(s.value_at(3), Some(&SlotValue::Dur(1.5, Unit::Seconds)));
        assert_eq!(s.value_at(4), Some(&SlotValue::Scalar(2.0)));
        // `-` carries the previous typed duration.
        let s = parse_slot_seq("[1/4b -]", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.value_at(1), Some(&SlotValue::Dur(0.25, Unit::Beats)));
        assert!(s.is_sustain(1));
    }

    #[test]
    fn array_slot_framing_and_errors() {
        // Every `||` spelling marks the slot non-cycling and holds `1`.
        for source in ["[0 1 ||]", "[0 1||]", "[0 1]||", "[0 1] ||"] {
            let s = parse_slot_seq(source, SeqKind::Pitch, 1).unwrap();
            assert_eq!(s.at(9), Some(1.0), "{source}");
        }
        for source in [
            "[0 1] |",
            "[0 1]|||",
            "[0 1 ||]||",
            "[0 || 1]",
            "[0 1",
            "[[0]]",
            "[0 1] [2 3]",
            "[0 1] foo",
            "[]",
            "[ | ]",
            "[ || ]",
        ] {
            assert!(
                parse_slot_seq(source, SeqKind::Pitch, 1).is_err(),
                "{source}"
            );
        }
        // `.` and duration grammar restrictions per kind.
        assert!(parse_slot_seq("[.]", SeqKind::Duration, 1).is_err());
        assert!(parse_slot_seq("[.]", SeqKind::Numeric, 1).is_err());
        assert!(parse_slot_seq("[-0.5]", SeqKind::Amp, 1).is_err());
        for source in ["[1/2]", "[-1/2b]", "[1/2b+1/4b]", "[1b*1b]"] {
            assert!(
                parse_slot_seq(source, SeqKind::Duration, 1).is_err(),
                "{source}"
            );
        }
        assert!(parse_slot_seq("[C]", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("[inf]", SeqKind::Numeric, 1).is_err());
    }

    #[test]
    fn array_chord_tokens() {
        let s = parse_slot_seq("[C3,Eb3,G3 - - -]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(
            s.value_at(0),
            Some(&SlotValue::Chord(vec![48.0, 51.0, 55.0]))
        );
        assert!(s.is_sustain(1));
        assert_eq!(s.value_at(1), s.value_at(0));

        let s = parse_slot_seq("[C3:m9]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(
            s.value_at(0),
            Some(&SlotValue::Chord(vec![48.0, 51.0, 55.0, 58.0, 62.0]))
        );
        // A named chord composes with commas, flattening in place.
        let s = parse_slot_seq("[C2,C3:m9]", SeqKind::Pitch, 1).unwrap();
        assert_eq!(
            s.value_at(0),
            Some(&SlotValue::Chord(vec![36.0, 48.0, 51.0, 55.0, 58.0, 62.0]))
        );

        let s = parse_slot_seq("[0,2,4,8]", SeqKind::Degree, 1).unwrap();
        assert_eq!(
            s.value_at(0),
            Some(&SlotValue::Chord(vec![0.0, 2.0, 4.0, 8.0]))
        );

        for source in ["[C3,]", "[,C3]", "[C3,,E3]", "[C3:unknown]", "[C:m9]"] {
            assert!(
                parse_slot_seq(source, SeqKind::Pitch, 1).is_err(),
                "{source}"
            );
        }
        assert!(parse_slot_seq("[C3,E3]", SeqKind::Transpose, 1).is_err());
    }

    #[test]
    fn durations_to_seconds_converts_typed_steps() {
        let s = parse_slot_seq("[1/4b 0.5s 250ms]", SeqKind::Duration, 1).unwrap();
        let converted = s.durations_to_seconds(120.0);
        assert_eq!(converted.at(0), Some(0.125));
        assert_eq!(converted.at(1), Some(0.5));
        assert_eq!(converted.at(2), Some(0.25));
    }

    #[test]
    fn sustain_errors() {
        let err = parse_slot_seq("-01", SeqKind::Pitch, 5).unwrap_err();
        assert_eq!(err.line, Some(5));
        assert!(parse_slot_seq("0.-1", SeqKind::Pitch, 1).is_err());
        assert!(parse_slot_seq("0.-1", SeqKind::Degree, 1).is_err());
        assert!(parse_slot_seq(".-", SeqKind::Pitch, 1).is_err());
        // A sustain after a rest is rejected, including a chain that lands on a rest.
        assert!(parse_slot_seq(".-", SeqKind::Degree, 1).is_err());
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

        let s = parse_slot_seq("0z||", SeqKind::Duration, 1).unwrap();
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(1), Some(35.0));
        assert_eq!(s.at(5), Some(35.0)); // holds
    }

    #[test]
    fn numeric_slot_sequences_match_duration_without_notes() {
        let s = parse_slot_seq("0z9", SeqKind::Numeric, 1).unwrap();
        assert_eq!(s.at(0), Some(0.0));
        assert_eq!(s.at(1), Some(35.0));
        assert_eq!(s.at(2), Some(9.0));
        let err = parse_slot_seq("1.2", SeqKind::Numeric, 4).unwrap_err();
        assert_eq!(err.line, Some(4));
    }

    #[test]
    fn milliseconds_are_seconds_over_a_thousand() {
        assert_eq!(eval("10ms", 120.0), TimedValue::Dur(0.01));
        assert_eq!(eval("-5ms", 120.0), TimedValue::Dur(-0.005));
        // A bare `m` is not a unit; the trailing byte is rejected.
        assert!(parse_timed_expr("10m", 1).is_err());
    }

    #[test]
    fn parse_hz_strips_one_trailing_hz_and_rejects_slots() {
        assert_eq!(parse_hz("2hz", 1).unwrap(), Expr::Num(2.0));
        assert_eq!(parse_hz("2", 1).unwrap(), Expr::Num(2.0));
        assert_eq!(
            parse_hz("1/2hz", 1).unwrap(),
            Expr::Div(Box::new(Expr::Num(1.0)), Box::new(Expr::Num(2.0)))
        );
        assert!(parse_hz("&rate", 1).is_err());
        assert!(parse_hz("hz", 1).is_err());
        assert!(parse_hz("", 1).is_err());
    }

    #[test]
    fn timed_slot_names_may_be_dotted() {
        let expr = parse_timed_expr("&a.b+1s", 1).unwrap();
        assert_eq!(expr.slots(), vec!["a.b"]);
    }

    #[test]
    fn duration_slots_reject_rests() {
        let err = parse_slot_seq("1.2", SeqKind::Duration, 7).unwrap_err();
        assert_eq!(err.line, Some(7));
        assert!(parse_slot_seq("|", SeqKind::Duration, 1).is_err());
    }

    fn note(source: &str) -> f64 {
        let bytes = source.as_bytes();
        let (midi, len) = try_parse_note_literal(bytes, 0, 1).unwrap().unwrap();
        assert_eq!(len, bytes.len());
        midi
    }

    #[test]
    fn note_literals_are_case_insensitive_and_midi_valued() {
        assert_eq!(note("A4"), 69.0);
        assert_eq!(note("C4"), 60.0);
        assert_eq!(note("C-4"), 60.0);
        assert_eq!(note("C#4"), 61.0);
        assert_eq!(note("Db4"), 61.0);
        assert_eq!(note("c3"), note("C3"));
        assert_eq!(note("c-3"), note("C-3"));
        assert_eq!(note("g#5"), note("G#5"));
        assert_eq!(note("dB3"), note("Db3"));
        assert_eq!(note("BB3"), note("Bb3"));
    }

    #[test]
    fn note_literals_report_partial_consumption() {
        // `C4-1` consumes only `C4`, leaving `-1` for the surrounding grammar.
        let bytes = b"C4-1";
        let (midi, len) = try_parse_note_literal(bytes, 0, 1).unwrap().unwrap();
        assert_eq!(midi, 60.0);
        assert_eq!(len, 2);
        // A note letter without an octave is an error, not a non-match.
        assert!(try_parse_note_literal(b"C", 0, 1).is_err());
        assert!(try_parse_note_literal(b"C#", 0, 1).is_err());
        assert!(try_parse_note_literal(b"x", 0, 1).unwrap().is_none());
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
    fn tie_expressions() {
        assert_eq!(
            parse_tie_expr("1+1", 1).unwrap(),
            Expr::Add(Box::new(Expr::Num(1.0)), Box::new(Expr::Num(1.0)))
        );
        assert_eq!(parse_tie_expr("&0", 1).unwrap().slots(), vec!["0"]);
        assert!(parse_tie_expr(".", 1).is_err());
        assert!(parse_tie_expr("0", 1).is_ok());
        assert!(parse_tie_expr("", 1).is_err());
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
        let expr = parse_timed_expr("1/(1b)", 1).unwrap();
        assert!(eval_timed(&expr, 1, 120.0, &|_| None).is_err());
    }

    #[test]
    fn timed_slots_scale_durations() {
        let expr = parse_timed_expr("1b*&f", 1).unwrap();
        assert_eq!(expr.slots(), vec!["f"]);
        let value = eval_timed(&expr, 1, 120.0, &|_| Some(TimedValue::Num(2.0))).unwrap();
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
    fn duration_fraction_literals_are_tight_primaries() {
        assert_eq!(eval("1/8b", 120.0), TimedValue::Dur(0.0625));
        assert_eq!(eval("3/16b", 120.0), TimedValue::Dur(0.09375));
        assert_eq!(eval("1/2s", 120.0), TimedValue::Dur(0.5));
        assert_eq!(eval("5/2ms", 120.0), TimedValue::Dur(0.0025));
        // `N/D<unit>` is now a duration literal rather than `num / dur`.
        assert_eq!(eval("1/1b", 120.0), TimedValue::Dur(0.5));
        assert_eq!(eval("1.5/2b", 120.0), TimedValue::Dur(0.375));
        assert_eq!(eval(".5/2s", 120.0), TimedValue::Dur(0.25));
        assert_eq!(eval("-1/8b", 120.0), TimedValue::Dur(-0.0625));
    }

    #[test]
    fn duration_compound_arithmetic() {
        assert_eq!(eval("1/8b+1/16b", 120.0), TimedValue::Dur(0.09375));
        assert_eq!(eval("1/8b*3", 120.0), TimedValue::Dur(0.1875));
        assert_eq!(eval("3*1/8b", 120.0), TimedValue::Dur(0.1875));
        assert_eq!(eval("1/8b/2", 120.0), TimedValue::Dur(0.03125));
        assert_eq!(eval("1b+1/8b", 120.0), TimedValue::Dur(0.5625));
        assert_eq!(eval("(1/2)/4b", 120.0), TimedValue::Dur(0.0625));
        // Direct parser calls also accept spaces around `/`, bypassing the
        // tight `N/D<unit>` primary via `DivDurLit`.
        assert_eq!(eval("(1+2) / 4b", 120.0), TimedValue::Dur(0.375));
        assert_eq!(eval("1 / 8b", 120.0), TimedValue::Dur(0.0625));
        assert_eq!(eval("1 / 2 / 4b", 120.0), TimedValue::Dur(0.0625));
    }

    #[test]
    fn duration_expression_fractions_and_postfix_units() {
        assert_eq!(eval("(1+2)/4b", 120.0), TimedValue::Dur(0.375));
        assert_eq!(eval("(1+2)b", 120.0), TimedValue::Dur(1.5));
        assert_eq!(eval("((1+2)/4)b", 120.0), TimedValue::Dur(0.375));
        let two = |_: &str| Some(TimedValue::Num(2.0));
        let value = eval_timed(&parse_timed_expr("(&a+1)/4b", 1).unwrap(), 1, 120.0, &two).unwrap();
        assert_eq!(value, Some(TimedValue::Dur(0.375)));
        let value = eval_timed(&parse_timed_expr("(&a+1)b", 1).unwrap(), 1, 120.0, &two).unwrap();
        assert_eq!(value, Some(TimedValue::Dur(1.5)));
        let value = eval_timed(&parse_timed_expr("&n/4b", 1).unwrap(), 1, 120.0, &two).unwrap();
        assert_eq!(value, Some(TimedValue::Dur(0.25)));
    }

    #[test]
    fn duration_slots_survive_apply_unit_and_div_dur_lit() {
        assert_eq!(parse_timed_expr("(&a+1)/4b", 1).unwrap().slots(), vec!["a"]);
        assert_eq!(parse_timed_expr("(&a+1)b", 1).unwrap().slots(), vec!["a"]);
        // A rest in either operand makes the whole expression a rest.
        let unit = parse_timed_expr("(&a+1)/4b", 1).unwrap();
        assert_eq!(eval_timed(&unit, 1, 120.0, &|_| None).unwrap(), None);
        let applied = parse_timed_expr("(&a+1)b", 1).unwrap();
        assert_eq!(eval_timed(&applied, 1, 120.0, &|_| None).unwrap(), None);
    }

    #[test]
    fn duration_ratios_are_dimensionless_numbers() {
        assert_eq!(eval("1s/1b", 120.0), TimedValue::Num(2.0));
        assert_eq!(eval("1b/2b", 120.0), TimedValue::Num(0.5));
        assert_eq!(eval("1b/1/8b", 120.0), TimedValue::Num(8.0));
        assert_eq!(eval("1b/(1/8b)", 120.0), TimedValue::Num(8.0));
        assert_eq!(eval("(1b+0.5s)/2b", 120.0), TimedValue::Num(1.0));
        assert_eq!(eval("(1s/1b)*100ms", 120.0), TimedValue::Dur(0.2));
    }

    #[test]
    fn duration_error_cases() {
        // Parse-time errors.
        for source in [
            "1/0b", "(1+2)/0b", "1b/0s", "10m", "1/8x", "(1+2)x", "10msx", "5s1", "1/8b.5",
        ] {
            assert!(parse_timed_expr(source, 1).is_err(), "{source}");
        }
        // Evaluation-time rejections.
        for source in [
            "1/(4b)", "1/(1b)", "1/(2*1b)", "1/-8b", "1/2/4b", "1b*1/8b", "1b*1b", "1+1/8b",
            "(1b)b",
        ] {
            let expr = parse_timed_expr(source, 1).unwrap();
            assert!(eval_timed(&expr, 1, 120.0, &|_| None).is_err(), "{source}");
        }
    }

    #[test]
    fn duration_curve_accepts_unified_grammar() {
        for (source, expected, curve) in [
            ("1/8b:exp", 0.0625, Curve::Exp),
            ("(1+2)/4b:lin", 0.375, Curve::Lin),
            ("1/8b+1/16b:exp", 0.09375, Curve::Exp),
            ("(1+2)ms:exp", 0.003, Curve::Exp),
        ] {
            let (expr, parsed_curve) = parse_duration_curve(source, 1).unwrap();
            assert_eq!(parsed_curve, curve, "{source}");
            assert_eq!(
                eval_timed(&expr, 1, 120.0, &|_| None).unwrap(),
                Some(TimedValue::Dur(expected)),
                "{source}"
            );
        }
    }

    #[test]
    fn duration_seconds_uses_unified_grammar() {
        for (source, expected) in [
            ("1/8b", 0.0625),
            ("(1+2)/4b", 0.375),
            ("(1+2)b", 1.5),
            ("1/8b+1/16b", 0.09375),
            ("(1s/1b)*50ms", 0.1),
        ] {
            assert_eq!(
                parse_duration_seconds(source, 1, 120.0).unwrap(),
                expected,
                "{source}"
            );
        }
        // A malformed mixed-type expression is no longer silently fixed up.
        for source in ["1+1/2b", "1s/1b", "1/(4b)", "1/2/4b", "&a/4b"] {
            assert!(
                parse_duration_seconds(source, 1, 120.0).is_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn db_sequence_tokens() {
        let s = parse_slot_seq("[0db -6db -12db]", SeqKind::Amp, 1).unwrap();
        assert_eq!(s.at(0), Some(1.0));
        assert!((s.at(1).unwrap() - 10f64.powf(-0.3)).abs() < 1e-12);
        assert!((s.at(2).unwrap() - 10f64.powf(-0.6)).abs() < 1e-12);
        // Case-insensitive, and amp still rejects negative linear values.
        assert_eq!(parse_slot_seq("[0dB]", SeqKind::Amp, 1).unwrap().at(0), Some(1.0));
        assert!(parse_slot_seq("[-0.5]", SeqKind::Amp, 1).is_err());
        assert!(parse_slot_seq("[10000db]", SeqKind::Amp, 1).is_err());
        // Note literals starting with `D` are untouched.
        assert_eq!(strict_number("Db4"), None);
    }

    #[test]
    fn db_timed_expressions() {
        assert!(matches!(eval("0db", 120.0), TimedValue::Num(n) if n == 1.0));
        assert!(matches!(eval("-6db", 120.0), TimedValue::Num(n) if (n - 10f64.powf(-0.3)).abs() < 1e-12));
        assert!(matches!(eval("(0)db", 120.0), TimedValue::Num(n) if n == 1.0));
        assert!(matches!(eval("(-6)db*1s", 120.0), TimedValue::Dur(d) if (d - 10f64.powf(-0.3)).abs() < 1e-12));
        assert!(parse_timed_expr("10000db", 1).is_err());
        assert!(parse_timed_expr("6dba", 1).is_err());
        // `db` cannot apply to a duration.
        let expr = parse_timed_expr("(1b)db", 1).unwrap();
        assert!(eval_timed(&expr, 1, 120.0, &|_| None).is_err());
    }
}
