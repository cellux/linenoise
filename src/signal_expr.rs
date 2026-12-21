//! General signal-expression parsing.
//!
//! A modulatable parameter (`pitch`, `degree`, `amp`, `transpose`) accepts a
//! signal expression over scalars, slot references (`&name`), and time-varying
//! signals (`~name`). Envelope signals (`~env`) participate as ordinary
//! operands, while slide signals (`~glide<target` / `~glide>target`) bind
//! tightly to their target: a slide is a `primary`, so `~glide<C4+&0` means
//! `(~glide<C4) + &0` and a compound target must be parenthesized.
//!
//! The parser produces [`RawSignalExpr`], which still names signals by string;
//! the evaluator resolves those names against the command's dynamic scope. Slot
//! and slide-target expressions are parsed with the same grammar, but note
//! literals are only recognized when `allow_notes` is set (in `pitch`), and `~`
//! signals are never allowed inside a slide target.

use crate::error::{Error, Result};
use crate::expr::Expr;
use crate::params::{
    db_to_linear, scan_db_unit, scan_duration_unit, to_seconds, try_parse_note_literal, Unit,
};
use crate::signal::SlideDir;
use crate::util::scan_identifier;

/// A parsed signal expression before signal declarations are resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum RawSignalExpr {
    /// A numeric literal. Note literals in `pitch` mode fold into this.
    Num(f64),
    /// A `&name` slot reference.
    Slot(String),
    /// A polyphonic chord: two or more note/number atoms separated by commas,
    /// or a single `Note:quality` named chord. Values are absolute MIDI notes
    /// in pitch mode and scale degrees in degree mode.
    Chord(Vec<f64>),
    /// A `~name` reference to a declared signal.
    Signal(String),
    /// A `~name<target` or `~name>target` slide reference.
    Slide {
        name: String,
        dir: SlideDir,
        target: Expr,
    },
    /// Internal synthetic binding for a block's voice pitch track.
    VoicePitch,
    /// Internal synthetic binding for a block's voice amp track.
    VoiceAmp,
    /// Internal synthetic binding for an intra-block signal tap. `post_bus`
    /// records which section (pre- or post-bus) owns the tap slot `id`.
    Tap {
        post_bus: bool,
        id: usize,
    },
    /// A postfix `(expr)db` gain conversion.
    Db(Box<RawSignalExpr>),
    Neg(Box<RawSignalExpr>),
    Add(Box<RawSignalExpr>, Box<RawSignalExpr>),
    Sub(Box<RawSignalExpr>, Box<RawSignalExpr>),
    Mul(Box<RawSignalExpr>, Box<RawSignalExpr>),
    Div(Box<RawSignalExpr>, Box<RawSignalExpr>),
}

impl RawSignalExpr {
    /// The distinct slot references contained in this expression, in order.
    pub fn slots(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_slots(&mut out);
        out
    }

    fn collect_slots(&self, out: &mut Vec<String>) {
        match self {
            RawSignalExpr::Num(_)
            | RawSignalExpr::Chord(_)
            | RawSignalExpr::Signal(_)
            | RawSignalExpr::VoicePitch
            | RawSignalExpr::VoiceAmp
            | RawSignalExpr::Tap { .. } => {}
            RawSignalExpr::Slot(name) => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            RawSignalExpr::Slide { target, .. } => {
                for name in target.slots() {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
            RawSignalExpr::Neg(e) => e.collect_slots(out),
            RawSignalExpr::Db(e) => e.collect_slots(out),
            RawSignalExpr::Add(a, b)
            | RawSignalExpr::Sub(a, b)
            | RawSignalExpr::Mul(a, b)
            | RawSignalExpr::Div(a, b) => {
                a.collect_slots(out);
                b.collect_slots(out);
            }
        }
    }
}

/// Parse a complete signal expression.
///
/// `allow_notes` enables note-name literals as primary atoms (used by `pitch`
/// and its slide targets). A stray `$` is reported as an error because variable
/// expansion happens textually before parsing.
pub fn parse_signal_expr(source: &str, allow_notes: bool, line: usize) -> Result<RawSignalExpr> {
    parse_with(source, allow_notes, false, None, line)
}

/// Parse a top-level command `pitch=`/`degree=` expression with chord atoms
/// enabled. `allow_notes` selects pitch (note literals) versus degree (plain
/// numbers); either way, comma-separated and `Note:quality` chords are
/// accepted.
pub fn parse_chord_signal_expr(
    source: &str,
    allow_notes: bool,
    line: usize,
) -> Result<RawSignalExpr> {
    parse_with(source, allow_notes, true, None, line)
}

fn parse_with(
    source: &str,
    allow_notes: bool,
    allow_chords: bool,
    duration_bpm: Option<f64>,
    line: usize,
) -> Result<RawSignalExpr> {
    let mut parser = Parser {
        bytes: source.as_bytes(),
        pos: 0,
        line,
        allow_notes,
        allow_chords,
        allow_signals: true,
        duration_bpm,
    };
    parser.finish()
}

/// Parse a signal expression in duration mode: it accepts `N/D<unit>`
/// literals, `(expr)<unit>` postfix units, `left / N<unit>` scaling and
/// `dur / dur` ratios, with the same explicit-unit checks as every other
/// duration parameter. Unitless numbers and signals represent seconds, so
/// audio taps and LFOs compose naturally.
///
/// This is the parser used by modulated duration parameters such as `delay
/// time`, `comb time`, `reverb decay`, and `haas time`.
pub fn parse_duration_signal_expr(source: &str, bpm: f64, line: usize) -> Result<RawSignalExpr> {
    parse_with(source, false, false, Some(bpm), line)
}

/// A parsed signal subexpression together with whether it carries an explicit
/// duration unit. `is_dur` is always `false` when `duration_bpm` is `None`.
struct ParsedExpr {
    expr: RawSignalExpr,
    /// True when this subexpression carries an explicit duration unit
    /// (`b`/`s`/`ms`), including a duration produced by the `N/D<unit>`
    /// shorthand or `(expr)<unit>`.
    is_dur: bool,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    allow_notes: bool,
    /// When set, an atom may be a comma-separated chord or `Note:quality`
    /// named chord. Only top-level command `pitch=`/`degree=` set this.
    allow_chords: bool,
    allow_signals: bool,
    /// When set, numeric primaries accept duration units and the `N/D<unit>`
    /// shorthand. Mutually exclusive with `allow_notes`.
    duration_bpm: Option<f64>,
}

impl Parser<'_> {
    fn finish(&mut self) -> Result<RawSignalExpr> {
        self.skip_ws();
        let parsed = self.parse_additive()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(Error::at(
                self.line,
                format!(
                    "unexpected character '{}' in expression",
                    self.bytes[self.pos] as char
                ),
            ));
        }
        Ok(parsed.expr)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ') | Some(b'\t')) {
            self.pos += 1;
        }
    }

    fn parse_additive(&mut self) -> Result<ParsedExpr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    let is_dur = left.is_dur || right.is_dur;
                    left = ParsedExpr {
                        expr: RawSignalExpr::Add(Box::new(left.expr), Box::new(right.expr)),
                        is_dur,
                    };
                }
                Some(b'-') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    let is_dur = left.is_dur || right.is_dur;
                    left = ParsedExpr {
                        expr: RawSignalExpr::Sub(Box::new(left.expr), Box::new(right.expr)),
                        is_dur,
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<ParsedExpr> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    if self.duration_bpm.is_some() && left.is_dur && right.is_dur {
                        return Err(Error::at(
                            self.line,
                            "invalid duration arithmetic: a duration cannot be multiplied by a duration",
                        ));
                    }
                    let is_dur = left.is_dur || right.is_dur;
                    left = ParsedExpr {
                        expr: RawSignalExpr::Mul(Box::new(left.expr), Box::new(right.expr)),
                        is_dur,
                    };
                }
                Some(b'/') => {
                    self.pos += 1;
                    self.skip_ws();
                    if let Some(bpm) = self.duration_bpm {
                        if let Some((denom, unit, consumed)) = self.try_parse_bare_dur_literal() {
                            if denom == 0.0 {
                                return Err(Error::at(self.line, "division by zero"));
                            }
                            self.pos += consumed;
                            if left.is_dur {
                                let scaled = to_seconds(denom, unit, bpm);
                                left = ParsedExpr {
                                    expr: RawSignalExpr::Div(
                                        Box::new(left.expr),
                                        Box::new(RawSignalExpr::Num(scaled)),
                                    ),
                                    is_dur: false,
                                };
                            } else {
                                let unit_seconds = to_seconds(1.0, unit, bpm);
                                left = ParsedExpr {
                                    expr: RawSignalExpr::Mul(
                                        Box::new(RawSignalExpr::Div(
                                            Box::new(left.expr),
                                            Box::new(RawSignalExpr::Num(denom)),
                                        )),
                                        Box::new(RawSignalExpr::Num(unit_seconds)),
                                    ),
                                    is_dur: true,
                                };
                            }
                            continue;
                        }
                    }
                    let right = self.parse_unary()?;
                    if self.duration_bpm.is_some() && !left.is_dur && right.is_dur {
                        return Err(Error::at(
                            self.line,
                            "invalid duration arithmetic: a number cannot be divided by a duration",
                        ));
                    }
                    let is_dur = left.is_dur && !right.is_dur;
                    left = ParsedExpr {
                        expr: RawSignalExpr::Div(Box::new(left.expr), Box::new(right.expr)),
                        is_dur,
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<ParsedExpr> {
        self.skip_ws();
        if self.allow_chords {
            if let Some(parsed) = self.try_parse_chord()? {
                return Ok(parsed);
            }
        }
        match self.peek() {
            Some(sign @ (b'+' | b'-')) => {
                let sign_value = if sign == b'-' { -1.0 } else { 1.0 };
                if let Some(parsed) = self.try_signed_db(sign_value)? {
                    return Ok(parsed);
                }
                self.pos += 1;
                let inner = self.parse_unary()?;
                if sign == b'-' {
                    Ok(ParsedExpr {
                        expr: RawSignalExpr::Neg(Box::new(inner.expr)),
                        is_dur: inner.is_dur,
                    })
                } else {
                    Ok(inner)
                }
            }
            _ => self.parse_primary(),
        }
    }

    /// Try to parse a signed `<digits>db` literal immediately after the sign.
    /// On any miss the position is left at the sign for ordinary unary
    /// handling.
    fn try_signed_db(&mut self, sign: f64) -> Result<Option<ParsedExpr>> {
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
        Ok(Some(ParsedExpr {
            expr: RawSignalExpr::Num(db_to_linear(sign * value, self.line)?),
            is_dur: false,
        }))
    }

    fn parse_primary(&mut self) -> Result<ParsedExpr> {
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
                if let Some(bpm) = self.duration_bpm {
                    // A postfix unit binds directly to the closing `)` with no
                    // intervening whitespace.
                    if let Some((unit, consumed)) = scan_duration_unit(self.bytes, self.pos) {
                        if inner.is_dur {
                            return Err(Error::at(
                                self.line,
                                "invalid duration arithmetic: cannot apply a unit to a duration",
                            ));
                        }
                        self.pos += consumed;
                        let unit_seconds = to_seconds(1.0, unit, bpm);
                        return Ok(ParsedExpr {
                            expr: RawSignalExpr::Mul(
                                Box::new(inner.expr),
                                Box::new(RawSignalExpr::Num(unit_seconds)),
                            ),
                            is_dur: true,
                        });
                    }
                    if scan_db_unit(self.bytes, self.pos) == Some(2) {
                        if inner.is_dur {
                            return Err(Error::at(
                                self.line,
                                "invalid duration arithmetic: cannot apply 'db' to a duration",
                            ));
                        }
                        self.pos += 2;
                        return Ok(ParsedExpr {
                            expr: RawSignalExpr::Db(Box::new(inner.expr)),
                            is_dur: false,
                        });
                    }
                    if matches!(self.peek(), Some(c) if c.is_ascii_alphabetic()) {
                        return Err(Error::at(self.line, "invalid duration unit after ')'"));
                    }
                } else if scan_db_unit(self.bytes, self.pos) == Some(2) {
                    self.pos += 2;
                    return Ok(ParsedExpr {
                        expr: RawSignalExpr::Db(Box::new(inner.expr)),
                        is_dur: false,
                    });
                }
                Ok(inner)
            }
            Some(b'&') => {
                self.pos += 1;
                let name = self.parse_identifier("expected a slot name after '&'")?;
                Ok(ParsedExpr {
                    expr: RawSignalExpr::Slot(name),
                    is_dur: false,
                })
            }
            Some(b'~') => {
                if !self.allow_signals {
                    return Err(Error::at(
                        self.line,
                        "a signal reference is not allowed inside a slide target",
                    ));
                }
                self.pos += 1;
                let name = self.parse_identifier("expected a signal name after '~'")?;
                match self.peek() {
                    Some(b'<') | Some(b'>') => {
                        let dir = if self.peek() == Some(b'<') {
                            SlideDir::Arriving
                        } else {
                            SlideDir::Departing
                        };
                        self.pos += 1;
                        let saved = self.allow_signals;
                        self.allow_signals = false;
                        let target = self.parse_slide_target();
                        self.allow_signals = saved;
                        let target = target?;
                        let is_dur = target.is_dur;
                        Ok(ParsedExpr {
                            expr: RawSignalExpr::Slide {
                                name,
                                dir,
                                target: to_scalar_expr(&target.expr, self.line)?,
                            },
                            is_dur,
                        })
                    }
                    _ => Ok(ParsedExpr {
                        expr: RawSignalExpr::Signal(name),
                        is_dur: false,
                    }),
                }
            }
            Some(0x01) => {
                // Internal synthetic bindings produced by block expansion:
                // `\x01p` is the voice pitch track, `\x01a` the voice amp
                // track, and `\x01t<0|1>:<id>;` an intra-block signal tap.
                // These are never writable from `.ln` syntax.
                self.pos += 1;
                let expr = match self.peek() {
                    Some(b'p') => {
                        self.pos += 1;
                        RawSignalExpr::VoicePitch
                    }
                    Some(b'a') => {
                        self.pos += 1;
                        RawSignalExpr::VoiceAmp
                    }
                    Some(b't') => self.parse_tap()?,
                    _ => return Err(Error::at(self.line, "invalid internal signal reference")),
                };
                Ok(ParsedExpr {
                    expr,
                    is_dur: false,
                })
            }
            Some(b'$') => Err(Error::at(
                self.line,
                "'$' introduces a variable that must be expanded before expression parsing",
            )),
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                if self.duration_bpm.is_some() {
                    self.parse_duration_atom()
                } else {
                    self.parse_number()
                }
            }
            Some(c) if self.allow_notes && c.is_ascii_alphabetic() => self.parse_note(),
            Some(c) => Err(Error::at(
                self.line,
                format!("unexpected character '{}' in expression", c as char),
            )),
            None => Err(Error::at(self.line, "unexpected end of expression")),
        }
    }

    /// Try to parse a chord atom at the current position.
    ///
    /// A chord is either a single `Note:quality` named chord, or two or more
    /// note/number elements separated by commas. A lone note or number is not
    /// a chord: the position is restored so ordinary unary parsing handles the
    /// leading sign and atom. A leading sign binds only to the first element,
    /// so `-1,1,3,7` is `[-1, 1, 3, 7]`.
    fn try_parse_chord(&mut self) -> Result<Option<ParsedExpr>> {
        let saved = self.pos;
        let Some(mut first) = self.parse_chord_element()? else {
            self.pos = saved;
            return Ok(None);
        };
        let named = first.len() > 1;
        self.skip_ws();
        let mut saw_comma = false;
        while self.peek() == Some(b',') {
            saw_comma = true;
            self.pos += 1;
            let Some(mut element) = self.parse_chord_element()? else {
                return Err(Error::at(self.line, "expected a chord element after ','"));
            };
            first.append(&mut element);
            self.skip_ws();
        }
        if !saw_comma && !named {
            self.pos = saved;
            return Ok(None);
        }
        Ok(Some(ParsedExpr {
            expr: RawSignalExpr::Chord(first),
            is_dur: false,
        }))
    }

    /// Parse one chord element: an optional sign followed by a note literal, a
    /// `Note:quality` named chord, or a decimal number.
    fn parse_chord_element(&mut self) -> Result<Option<Vec<f64>>> {
        self.skip_ws();
        let sign_pos = self.pos;
        let sign = match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                1.0
            }
            Some(b'-') => {
                self.pos += 1;
                -1.0
            }
            _ => 1.0,
        };
        let had_sign = self.pos != sign_pos;
        if had_sign {
            let after_sign = self.pos;
            self.skip_ws();
            let number_start = self.pos;
            if matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == b'.') {
                let number_saved = self.pos;
                if let Ok(value) = self.scan_number() {
                    if scan_db_unit(self.bytes, self.pos) == Some(2) {
                        self.pos += 2;
                        // A sign immediately adjacent to the digits applies
                        // inside the dB conversion (`-6db`); whitespace makes
                        // it ordinary unary negation (`- 6db`).
                        let lin = if number_start == after_sign {
                            db_to_linear(sign * value, self.line)?
                        } else {
                            sign * db_to_linear(value, self.line)?
                        };
                        return Ok(Some(vec![lin]));
                    }
                }
                self.pos = number_saved;
            }
            // Not a signed dB literal: rewind to just after the sign and let
            // the generic element body handle it.
            self.pos = after_sign;
        }
        let Some(mut values) = self.parse_chord_element_body()? else {
            return Ok(None);
        };
        for value in &mut values {
            *value *= sign;
        }
        Ok(Some(values))
    }

    fn parse_chord_element_body(&mut self) -> Result<Option<Vec<f64>>> {
        self.skip_ws();
        if self.allow_notes {
            if let Some(values) = self.parse_note_element()? {
                return Ok(Some(values));
            }
        }
        if matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == b'.') {
            let value = self.scan_number()?;
            if scan_db_unit(self.bytes, self.pos) == Some(2) {
                self.pos += 2;
                return Ok(Some(vec![db_to_linear(value, self.line)?]));
            }
            return Ok(Some(vec![value]));
        }
        Ok(None)
    }

    /// Parse a note literal, optionally followed by `:quality`.
    fn parse_note_element(&mut self) -> Result<Option<Vec<f64>>> {
        let Some((root, note_end)) = try_parse_note_literal(self.bytes, self.pos, self.line)?
        else {
            return Ok(None);
        };
        if self.bytes.get(note_end) == Some(&b':') {
            let start = note_end + 1;
            let mut end = start;
            while let Some(&c) = self.bytes.get(end) {
                if c.is_ascii_alphanumeric() || c == b'#' {
                    end += 1;
                } else {
                    break;
                }
            }
            let quality = std::str::from_utf8(&self.bytes[start..end])
                .map_err(|_| Error::at(self.line, "invalid chord quality"))?;
            let Some(offsets) = crate::chord::quality_offsets(quality) else {
                return Err(Error::at(
                    self.line,
                    format!("unknown chord quality '{}'", quality),
                ));
            };
            self.pos = end;
            return Ok(Some(
                offsets.iter().map(|offset| root + *offset as f64).collect(),
            ));
        }
        self.pos = note_end;
        Ok(Some(vec![root]))
    }

    /// Parse a slide target: a unary sign applied to a scalar primary.
    ///
    /// Binary operators are deliberately excluded so a slide binds tightly;
    /// `~glide<1/2` is `(~glide<1) / 2`, and a compound target needs
    /// parentheses.
    fn parse_slide_target(&mut self) -> Result<ParsedExpr> {
        self.skip_ws();
        if self.allow_chords {
            if let Some(parsed) = self.try_parse_chord()? {
                return Ok(parsed);
            }
        }
        match self.peek() {
            Some(sign @ (b'+' | b'-')) => {
                let sign_value = if sign == b'-' { -1.0 } else { 1.0 };
                if let Some(parsed) = self.try_signed_db(sign_value)? {
                    return Ok(parsed);
                }
                self.pos += 1;
                let inner = self.parse_slide_target()?;
                if sign == b'-' {
                    Ok(ParsedExpr {
                        expr: RawSignalExpr::Neg(Box::new(inner.expr)),
                        is_dur: inner.is_dur,
                    })
                } else {
                    Ok(inner)
                }
            }
            _ => self.parse_primary(),
        }
    }

    /// Parse a `\x01t<0|1>:<id>;` tap sentinel.
    fn parse_tap(&mut self) -> Result<RawSignalExpr> {
        // Consume the `t`.
        self.pos += 1;
        let post_bus = match self.peek() {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return Err(Error::at(self.line, "invalid internal tap reference")),
        };
        self.pos += 1;
        if self.peek() != Some(b':') {
            return Err(Error::at(self.line, "invalid internal tap reference"));
        }
        self.pos += 1;
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start || self.peek() != Some(b';') {
            return Err(Error::at(self.line, "invalid internal tap reference"));
        }
        let id = std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()
            .and_then(|text| text.parse::<usize>().ok())
            .ok_or_else(|| Error::at(self.line, "invalid internal tap reference"))?;
        self.pos += 1;
        Ok(RawSignalExpr::Tap { post_bus, id })
    }

    fn parse_identifier(&mut self, message: &str) -> Result<String> {
        let start = self.pos;
        let end =
            scan_identifier(self.bytes, start).ok_or_else(|| Error::at(self.line, message))?;
        self.pos = end;
        Ok(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
    }

    fn parse_note(&mut self) -> Result<ParsedExpr> {
        match try_parse_note_literal(self.bytes, self.pos, self.line)? {
            Some((midi, pos)) => {
                self.pos = pos;
                Ok(ParsedExpr {
                    expr: RawSignalExpr::Num(midi),
                    is_dur: false,
                })
            }
            None => Err(Error::at(
                self.line,
                format!(
                    "unexpected character '{}' in expression",
                    self.bytes[self.pos] as char
                ),
            )),
        }
    }

    fn parse_number(&mut self) -> Result<ParsedExpr> {
        let value = self.scan_number()?;
        if scan_db_unit(self.bytes, self.pos) == Some(2) {
            self.pos += 2;
            return Ok(ParsedExpr {
                expr: RawSignalExpr::Num(db_to_linear(value, self.line)?),
                is_dur: false,
            });
        }
        Ok(ParsedExpr {
            expr: RawSignalExpr::Num(value),
            is_dur: false,
        })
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

    /// Parse a numeric literal in duration mode, folding `ms`/`s`/`b` suffixes
    /// and the tight `N/D<unit>` shorthand into seconds.
    fn parse_duration_atom(&mut self) -> Result<ParsedExpr> {
        let bpm = self
            .duration_bpm
            .expect("parse_duration_atom is only called in duration mode");
        let num1 = self.scan_number()?;
        if let Some((unit, consumed)) = scan_duration_unit(self.bytes, self.pos) {
            self.pos += consumed;
            return Ok(ParsedExpr {
                expr: RawSignalExpr::Num(to_seconds(num1, unit, bpm)),
                is_dur: true,
            });
        }
        if scan_db_unit(self.bytes, self.pos) == Some(2) {
            self.pos += 2;
            return Ok(ParsedExpr {
                expr: RawSignalExpr::Num(db_to_linear(num1, self.line)?),
                is_dur: false,
            });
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
                if let Ok(num2) = self.scan_number() {
                    if let Some((unit, consumed)) = scan_duration_unit(self.bytes, self.pos) {
                        if num2 == 0.0 {
                            return Err(Error::at(self.line, "division by zero"));
                        }
                        self.pos += consumed;
                        return Ok(ParsedExpr {
                            expr: RawSignalExpr::Num(to_seconds(num1 / num2, unit, bpm)),
                            is_dur: true,
                        });
                    }
                }
            }
            self.pos = slash;
        }
        Ok(ParsedExpr {
            expr: RawSignalExpr::Num(num1),
            is_dur: false,
        })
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

/// Convert a signal subtree without `~` references into a scalar [`Expr`].
fn to_scalar_expr(raw: &RawSignalExpr, line: usize) -> Result<Expr> {
    match raw {
        RawSignalExpr::Num(n) => Ok(Expr::Num(*n)),
        RawSignalExpr::Slot(name) => Ok(Expr::Slot(name.clone())),
        RawSignalExpr::Neg(e) => Ok(Expr::Neg(Box::new(to_scalar_expr(e, line)?))),
        RawSignalExpr::Db(e) => Ok(Expr::Db(Box::new(to_scalar_expr(e, line)?))),
        RawSignalExpr::Add(a, b) => Ok(Expr::Add(
            Box::new(to_scalar_expr(a, line)?),
            Box::new(to_scalar_expr(b, line)?),
        )),
        RawSignalExpr::Sub(a, b) => Ok(Expr::Sub(
            Box::new(to_scalar_expr(a, line)?),
            Box::new(to_scalar_expr(b, line)?),
        )),
        RawSignalExpr::Mul(a, b) => Ok(Expr::Mul(
            Box::new(to_scalar_expr(a, line)?),
            Box::new(to_scalar_expr(b, line)?),
        )),
        RawSignalExpr::Div(a, b) => Ok(Expr::Div(
            Box::new(to_scalar_expr(a, line)?),
            Box::new(to_scalar_expr(b, line)?),
        )),
        RawSignalExpr::Chord(values) => Ok(Expr::Chord(values.clone())),
        RawSignalExpr::Signal(_)
        | RawSignalExpr::Slide { .. }
        | RawSignalExpr::VoicePitch
        | RawSignalExpr::VoiceAmp
        | RawSignalExpr::Tap { .. } => Err(Error::at(
            line,
            "a signal reference is not allowed inside a slide target",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> RawSignalExpr {
        parse_signal_expr(source, false, 1).unwrap()
    }

    fn parse_pitch(source: &str) -> RawSignalExpr {
        parse_signal_expr(source, true, 1).unwrap()
    }

    fn num(n: f64) -> Box<RawSignalExpr> {
        Box::new(RawSignalExpr::Num(n))
    }

    #[test]
    fn arithmetic_and_slots() {
        assert_eq!(
            parse("1+2*3"),
            RawSignalExpr::Add(num(1.0), Box::new(RawSignalExpr::Mul(num(2.0), num(3.0))))
        );
        assert_eq!(parse("&a").slots(), vec!["a"]);
        assert_eq!(parse("1/4"), RawSignalExpr::Div(num(1.0), num(4.0)));
    }

    #[test]
    fn chord_atoms_parse_in_pitch_and_degree_modes() {
        let chord = parse_chord_signal_expr("C3,E3,G3", true, 1).unwrap();
        assert_eq!(chord, RawSignalExpr::Chord(vec![48.0, 52.0, 55.0]));

        // A lone note is not a chord.
        assert_eq!(
            parse_chord_signal_expr("C3", true, 1).unwrap(),
            RawSignalExpr::Num(48.0)
        );

        // A leading sign binds only to the first element.
        assert_eq!(
            parse_chord_signal_expr("-1,1,3,7", false, 1).unwrap(),
            RawSignalExpr::Chord(vec![-1.0, 1.0, 3.0, 7.0])
        );
        // A signed lone number is still ordinary unary negation.
        assert_eq!(
            parse_chord_signal_expr("-1", false, 1).unwrap(),
            RawSignalExpr::Neg(num(1.0))
        );

        // Named chords are chords even without commas.
        assert_eq!(
            parse_chord_signal_expr("C3:m9", true, 1).unwrap(),
            RawSignalExpr::Chord(vec![48.0, 51.0, 55.0, 58.0, 62.0])
        );
        assert_eq!(
            parse_chord_signal_expr("C2,C3:m9", true, 1).unwrap(),
            RawSignalExpr::Chord(vec![36.0, 48.0, 51.0, 55.0, 58.0, 62.0])
        );

        // Arithmetic binds looser than the comma chord.
        assert_eq!(
            parse_chord_signal_expr("C3,E3,G3+12", true, 1).unwrap(),
            RawSignalExpr::Add(
                Box::new(RawSignalExpr::Chord(vec![48.0, 52.0, 55.0])),
                num(12.0)
            )
        );

        for source in ["C3,", ",C3", "C3,,E3", "C3:unknown"] {
            assert!(
                parse_chord_signal_expr(source, true, 1).is_err(),
                "{source}"
            );
        }
        // Without chord mode a comma is a syntax error.
        assert!(parse_signal_expr("C3,E3", true, 1).is_err());
    }

    #[test]
    fn dotted_slot_and_signal_names_scan_fully() {
        assert_eq!(parse("&o1.env").slots(), vec!["o1.env"]);
        assert_eq!(
            parse("~lfo1.rate"),
            RawSignalExpr::Signal("lfo1.rate".to_string())
        );
        // `&a.b+1` is `(&a.b) + 1`, so `-`/`.` arithmetic stays unambiguous.
        assert_eq!(
            parse("&a.b+1"),
            RawSignalExpr::Add(Box::new(RawSignalExpr::Slot("a.b".to_string())), num(1.0))
        );
        assert!(parse_signal_expr("&.a", false, 1).is_err());
        assert!(parse_signal_expr("&a.", false, 1).is_err());
    }

    #[test]
    fn envelopes_are_operands() {
        let expr = parse("~env*0.5");
        assert_eq!(
            expr,
            RawSignalExpr::Mul(Box::new(RawSignalExpr::Signal("env".to_string())), num(0.5))
        );
        assert_eq!(
            parse("~e1+~e2"),
            RawSignalExpr::Add(
                Box::new(RawSignalExpr::Signal("e1".to_string())),
                Box::new(RawSignalExpr::Signal("e2".to_string()))
            )
        );
    }

    #[test]
    fn slides_bind_tightly() {
        // `~glide<C4+&0` is `(~glide<C4) + &0`.
        let expr = parse_pitch("~glide<C4+&0");
        match expr {
            RawSignalExpr::Add(left, right) => {
                assert!(matches!(*left, RawSignalExpr::Slide { .. }));
                assert_eq!(*right, RawSignalExpr::Slot("0".to_string()));
            }
            other => panic!("expected add, got {other:?}"),
        }
        // `~glide<(C4+&0)` slides to the parenthesized target.
        match parse_pitch("~glide<(C4+&0)") {
            RawSignalExpr::Slide { target, .. } => {
                assert_eq!(target.slots(), vec!["0"]);
            }
            other => panic!("expected slide, got {other:?}"),
        }
        // `~glide<1/2` is `(~glide<1) / 2`.
        match parse("~glide<1/2") {
            RawSignalExpr::Div(left, right) => {
                assert!(matches!(*left, RawSignalExpr::Slide { .. }));
                assert_eq!(*right, RawSignalExpr::Num(2.0));
            }
            other => panic!("expected div, got {other:?}"),
        }
        // `~glide<(1/2)` slides to the parenthesized scalar expression.
        match parse("~glide<(1/2)") {
            RawSignalExpr::Slide { target, .. } => {
                assert_eq!(
                    target,
                    Expr::Div(Box::new(Expr::Num(1.0)), Box::new(Expr::Num(2.0)))
                );
            }
            other => panic!("expected slide, got {other:?}"),
        }
        // A negative target is a unary sign on a scalar primary.
        match parse("~glide<-5") {
            RawSignalExpr::Slide { target, .. } => {
                assert_eq!(target, Expr::Neg(Box::new(Expr::Num(5.0))));
            }
            other => panic!("expected slide, got {other:?}"),
        }
    }

    #[test]
    fn slide_targets_may_reference_slots() {
        match parse("~glide<&0") {
            RawSignalExpr::Slide { target, .. } => {
                assert_eq!(target, Expr::Slot("0".to_string()));
            }
            other => panic!("expected slide, got {other:?}"),
        }
    }

    #[test]
    fn chord_slide_targets_parse() {
        match parse_chord_signal_expr("~glide<C3,E3,G3", true, 1).unwrap() {
            RawSignalExpr::Slide { target, .. } => {
                assert_eq!(target, Expr::Chord(vec![48.0, 52.0, 55.0]));
            }
            other => panic!("expected slide, got {other:?}"),
        }
        // Arithmetic after the target binds to the whole slide signal, exactly
        // as it does for a scalar target.
        match parse_chord_signal_expr("~glide<C3,E3,G3+12", true, 1).unwrap() {
            RawSignalExpr::Add(left, right) => {
                assert!(matches!(*left, RawSignalExpr::Slide { .. }));
                assert_eq!(*right, RawSignalExpr::Num(12.0));
            }
            other => panic!("expected add, got {other:?}"),
        }
        // A negative scalar target stays ordinary unary negation.
        match parse_chord_signal_expr("~glide<-5", true, 1).unwrap() {
            RawSignalExpr::Slide { target, .. } => {
                assert_eq!(target, Expr::Neg(Box::new(Expr::Num(5.0))));
            }
            other => panic!("expected slide, got {other:?}"),
        }
        // Chord atoms are still rejected without chord mode.
        assert!(parse_signal_expr("~glide<C3,E3", true, 1).is_err());
    }

    #[test]
    fn note_literals_fold_in_pitch_mode() {
        assert_eq!(parse_pitch("C4"), RawSignalExpr::Num(60.0));
        assert_eq!(parse_pitch("C4-1").slots(), Vec::<String>::new());
        // C4-1 is 60 - 1, not a note named "C4-1".
        assert_eq!(parse_pitch("C4-1"), RawSignalExpr::Sub(num(60.0), num(1.0)));
        assert_eq!(parse_pitch("C-4"), RawSignalExpr::Num(60.0));
        // Notes are not recognized outside pitch mode.
        assert!(parse_signal_expr("C4", false, 1).is_err());
        assert!(parse_signal_expr("C", true, 1).is_err());
        assert!(parse_signal_expr("C#", true, 1).is_err());
    }

    #[test]
    fn signals_are_forbidden_inside_slide_targets() {
        assert!(parse_signal_expr("~s<~env", true, 1).is_err());
        assert!(parse_signal_expr("~s<(C4+~env)", true, 1).is_err());
        assert!(parse_signal_expr("~s1<(~s2<C4)", false, 1).is_err());
    }

    #[test]
    fn trailing_garbage_and_variables_are_rejected() {
        assert!(parse_signal_expr("1 2", false, 1).is_err());
        assert!(parse_signal_expr("$x", false, 1).is_err());
        assert!(parse_signal_expr("", false, 1).is_err());
        assert!(parse_signal_expr("~", false, 1).is_err());
        assert!(parse_signal_expr("&", false, 1).is_err());
    }

    #[test]
    fn db_literals_in_signal_expressions() {
        assert!(matches!(parse("0db"), RawSignalExpr::Num(n) if n == 1.0));
        assert!(
            matches!(parse("-6db"), RawSignalExpr::Num(n) if (n - 10f64.powf(-0.3)).abs() < 1e-15)
        );
        assert!(matches!(parse("(~lfo*6)db"), RawSignalExpr::Db(_)));
        assert!(matches!(parse("(-6)db"), RawSignalExpr::Db(_)));
        assert!(matches!(parse("(0)db"), RawSignalExpr::Db(_)));
        // A signed dB literal is a single positive atom.
        assert!(matches!(parse("--6db"), RawSignalExpr::Neg(_)));

        assert!(parse_signal_expr("10000db", false, 1).is_err());
        assert!(parse_signal_expr("+10000db", false, 1).is_err());
        // Postfix folds at runtime, not parse time.
        assert!(parse_signal_expr("(10000)db", false, 1).is_ok());
        for source in ["6dba", "6db2", "6d"] {
            assert!(parse_signal_expr(source, false, 1).is_err(), "{source}");
        }
    }

    #[test]
    fn db_chord_elements() {
        let lin6 = 10f64.powf(6.0 / 20.0);
        let linneg6 = 10f64.powf(-6.0 / 20.0);
        // No whitespace: the sign applies inside the dB conversion.
        assert_eq!(
            parse_chord_signal_expr("-6db,0db", false, 1).unwrap(),
            RawSignalExpr::Chord(vec![linneg6, 1.0])
        );
        // Whitespace: ordinary unary negation of the dB value.
        assert_eq!(
            parse_chord_signal_expr("- 6db,0db", false, 1).unwrap(),
            RawSignalExpr::Chord(vec![-lin6, 1.0])
        );
    }

    #[test]
    fn db_in_duration_mode() {
        assert!(matches!(dur("(-6)db*1s"), RawSignalExpr::Mul(_, _)));
        assert!(matches!(dur("10db"), RawSignalExpr::Num(_)));
        // `db` cannot apply to a duration.
        assert!(parse_duration_signal_expr("(1b)db", 120.0, 1).is_err());
        assert!(parse_duration_signal_expr("(10ms)db", 120.0, 1).is_err());
        for source in ["5x", "1/8x"] {
            assert!(parse_duration_signal_expr(source, 120.0, 1).is_err(), "{source}");
        }
    }

    fn dur(source: &str) -> RawSignalExpr {
        parse_duration_signal_expr(source, 120.0, 1).unwrap()
    }

    fn approx_eq(a: &RawSignalExpr, b: f64) -> bool {
        matches!(a, RawSignalExpr::Num(n) if (n - b).abs() < 1e-12)
    }

    #[test]
    fn duration_literals_fold_units() {
        assert!(approx_eq(&dur("10ms"), 0.01));
        assert!(approx_eq(&dur("0.5s"), 0.5));
        assert!(approx_eq(&dur("1b"), 0.5));
        assert!(approx_eq(&dur("1/8b"), 0.0625));
        assert!(approx_eq(&dur("3/16b"), 0.09375));
        assert!(approx_eq(&dur("1/2s"), 0.5));
        assert!(approx_eq(&dur("5/2ms"), 0.0025));
        // Unitless numbers are plain seconds.
        assert!(approx_eq(&dur("0.25"), 0.25));
    }

    #[test]
    fn duration_shorthand_backtracks_ordinary_division() {
        // `1/2` has no trailing unit, so ordinary division applies.
        assert_eq!(dur("1/2"), RawSignalExpr::Div(num(1.0), num(2.0)));
        // `1/~lfo` is also ordinary division.
        assert!(matches!(dur("1/~lfo"), RawSignalExpr::Div(_, _)));
    }

    #[test]
    fn duration_signals_compose() {
        assert!(matches!(dur("1/8b+~lfo*4ms"), RawSignalExpr::Add(_, _)));
        assert!(matches!(dur("~glide<1/8b"), RawSignalExpr::Slide { .. }));
        assert!(dur("~lfo*0.005").slots().is_empty());
    }

    #[test]
    fn duration_errors_are_reported() {
        assert!(parse_duration_signal_expr("1/0b", 120.0, 1).is_err());
        assert!(parse_duration_signal_expr("5x", 120.0, 1).is_err());
        assert!(parse_duration_signal_expr("1/8x", 120.0, 1).is_err());
    }

    fn eval_const(expr: &RawSignalExpr) -> f64 {
        fn go(expr: &RawSignalExpr) -> Option<f64> {
            match expr {
                RawSignalExpr::Num(n) => Some(*n),
                RawSignalExpr::Neg(e) => go(e).map(|n| -n),
                RawSignalExpr::Add(a, b) => Some(go(a)? + go(b)?),
                RawSignalExpr::Sub(a, b) => Some(go(a)? - go(b)?),
                RawSignalExpr::Mul(a, b) => Some(go(a)? * go(b)?),
                RawSignalExpr::Div(a, b) => Some(go(a)? / go(b)?),
                _ => None,
            }
        }
        go(expr).expect("expression is constant")
    }

    #[test]
    fn duration_fraction_forms_evaluate_to_seconds() {
        for (source, expected) in [
            ("1/8b", 0.0625),
            ("(1+2)/4b", 0.375),
            ("(1+2)b", 1.5),
            ("((1+2)/4)b", 0.375),
            ("(1/2)/4b", 0.0625),
            ("1s/4b", 0.5),
            ("(1s/4b)*1b", 0.25),
            ("1b/1/8b", 8.0),
            ("0.1+4ms", 0.104),
            ("(1+2) / 4b", 0.375),
            ("1 / 8b", 0.0625),
            ("1 / 2 / 4b", 0.0625),
        ] {
            let expr = dur(source);
            assert!(
                (eval_const(&expr) - expected).abs() < 1e-12,
                "{source}: {expr:?}"
            );
        }
    }

    #[test]
    fn duration_forms_stay_dynamic_with_signals() {
        assert!(matches!(dur("(1+2)/4b+~lfo*4ms"), RawSignalExpr::Add(_, _)));
        assert!(matches!(dur("~lfo/4b"), RawSignalExpr::Mul(_, _)));
        assert!(matches!(dur("~lfo*0.005"), RawSignalExpr::Mul(_, _)));
        assert!(approx_eq(&dur("0.25"), 0.25));
        assert!((eval_const(&dur("1/2")) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn slide_targets_use_unified_duration_grammar() {
        for source in ["~glide<1/8b", "~glide<(1+2)b", "~glide<((1+2)/4b)"] {
            assert!(
                matches!(dur(source), RawSignalExpr::Slide { .. }),
                "{source}"
            );
        }
        // `~glide<(1+2)/4b` is `(~glide<(1+2)) / 4b`, scaled to seconds.
        assert!(matches!(dur("~glide<(1+2)/4b"), RawSignalExpr::Mul(_, _)));
        // `~glide<1/8b/2b` is the dimensionless ratio `(~glide<1/8b) / 2b`.
        assert!(matches!(dur("~glide<1/8b/2b"), RawSignalExpr::Div(_, _)));
        assert!(parse_duration_signal_expr("~glide<1/8x", 120.0, 1).is_err());
    }

    #[test]
    fn duration_explicit_unit_errors_are_reported() {
        for source in [
            "1/0b", "(1+2)/0b", "1/(4b)", "1/(1+2)b", "1/2/4b", "1b*1b", "1b*1/8b", "(1b)b", "5x",
            "1/8x", "(1+2)x",
        ] {
            assert!(
                parse_duration_signal_expr(source, 120.0, 1).is_err(),
                "{source}"
            );
        }
    }
}
