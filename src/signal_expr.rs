//! General signal-expression parsing.
//!
//! A modulatable parameter (`pitch`, `amp`, `transpose`) accepts a signal
//! expression over scalars, slot references (`&name`), and time-varying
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
use crate::params::try_parse_note_literal;
use crate::signal::SlideDir;
use crate::util::scan_identifier;

/// A parsed signal expression before signal declarations are resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum RawSignalExpr {
    /// A numeric literal. Note literals in `pitch` mode fold into this.
    Num(f64),
    /// A `&name` slot reference.
    Slot(String),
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
    let mut parser = Parser {
        bytes: source.as_bytes(),
        pos: 0,
        line,
        allow_notes,
        allow_signals: true,
    };
    parser.skip_ws();
    let expr = parser.parse_additive()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(Error::at(
            line,
            format!(
                "unexpected character '{}' in expression",
                parser.bytes[parser.pos] as char
            ),
        ));
    }
    Ok(expr)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    allow_notes: bool,
    allow_signals: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ') | Some(b'\t')) {
            self.pos += 1;
        }
    }

    fn parse_additive(&mut self) -> Result<RawSignalExpr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    left = RawSignalExpr::Add(Box::new(left), Box::new(right));
                }
                Some(b'-') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    left = RawSignalExpr::Sub(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<RawSignalExpr> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = RawSignalExpr::Mul(Box::new(left), Box::new(right));
                }
                Some(b'/') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = RawSignalExpr::Div(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<RawSignalExpr> {
        self.skip_ws();
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                let inner = self.parse_unary()?;
                Ok(RawSignalExpr::Neg(Box::new(inner)))
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<RawSignalExpr> {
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
                let name = self.parse_identifier("expected a slot name after '&'")?;
                Ok(RawSignalExpr::Slot(name))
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
                        Ok(RawSignalExpr::Slide {
                            name,
                            dir,
                            target: to_scalar_expr(&target?, self.line)?,
                        })
                    }
                    _ => Ok(RawSignalExpr::Signal(name)),
                }
            }
            Some(0x01) => {
                // Internal synthetic bindings produced by block expansion:
                // `\x01p` is the voice pitch track, `\x01a` the voice amp
                // track, and `\x01t<0|1>:<id>;` an intra-block signal tap.
                // These are never writable from `.ln` syntax.
                self.pos += 1;
                match self.peek() {
                    Some(b'p') => {
                        self.pos += 1;
                        Ok(RawSignalExpr::VoicePitch)
                    }
                    Some(b'a') => {
                        self.pos += 1;
                        Ok(RawSignalExpr::VoiceAmp)
                    }
                    Some(b't') => self.parse_tap(),
                    _ => Err(Error::at(self.line, "invalid internal signal reference")),
                }
            }
            Some(b'$') => Err(Error::at(
                self.line,
                "'$' introduces a variable that must be expanded before expression parsing",
            )),
            Some(c) if c.is_ascii_digit() || c == b'.' => self.parse_number(),
            Some(c) if self.allow_notes && c.is_ascii_alphabetic() => self.parse_note(),
            Some(c) => Err(Error::at(
                self.line,
                format!("unexpected character '{}' in expression", c as char),
            )),
            None => Err(Error::at(self.line, "unexpected end of expression")),
        }
    }

    /// Parse a slide target: a unary sign applied to a scalar primary.
    ///
    /// Binary operators are deliberately excluded so a slide binds tightly;
    /// `~glide<1/2` is `(~glide<1) / 2`, and a compound target needs
    /// parentheses.
    fn parse_slide_target(&mut self) -> Result<RawSignalExpr> {
        self.skip_ws();
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_slide_target()
            }
            Some(b'-') => {
                self.pos += 1;
                let inner = self.parse_slide_target()?;
                Ok(RawSignalExpr::Neg(Box::new(inner)))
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

    fn parse_note(&mut self) -> Result<RawSignalExpr> {
        match try_parse_note_literal(self.bytes, self.pos, self.line)? {
            Some((midi, pos)) => {
                self.pos = pos;
                Ok(RawSignalExpr::Num(midi))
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

    fn parse_number(&mut self) -> Result<RawSignalExpr> {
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
            .map(RawSignalExpr::Num)
            .map_err(|_| Error::at(self.line, format!("invalid number '{}'", text)))
    }
}

/// Convert a signal subtree without `~` references into a scalar [`Expr`].
fn to_scalar_expr(raw: &RawSignalExpr, line: usize) -> Result<Expr> {
    match raw {
        RawSignalExpr::Num(n) => Ok(Expr::Num(*n)),
        RawSignalExpr::Slot(name) => Ok(Expr::Slot(name.clone())),
        RawSignalExpr::Neg(e) => Ok(Expr::Neg(Box::new(to_scalar_expr(e, line)?))),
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
}
