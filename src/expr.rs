//! Numeric expression parsing and evaluation.
//!
//! The grammar supports decimal integers and floats, sequence (slot)
//! references (`&name`), unary `+`/`-`, binary `+ - * /`, and parentheses.
//! Rationals such as `1/4` fall out of ordinary division. Evaluation is per
//! step: a sequence reference resolves to the value that slot holds for the
//! step being rendered, and a reference that resolves to a rest (`.`) makes the
//! whole expression a rest.
//!
//! Variable references (`$name`) are expanded textually *before* an expression
//! is parsed, so the parser never sees a `$`; a stray `$` is reported as an
//! error. Sequence references remain operands in the parsed expression so that
//! they keep their parameter-specific meaning and participate in sequence
//! arithmetic and command-length discovery.

use crate::error::{Error, Result};
use crate::params::{db_to_linear, scan_db_unit};
use crate::util::scan_identifier;

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Slot(String),
    /// A polyphonic chord literal. Only produced inside a slide target, where
    /// [`eval_voices`] reads it a lane at a time; scalar [`eval`] rejects it.
    Chord(Vec<f64>),
    /// A postfix `(expr)db` gain conversion: `10^(e / 20)`, or a signed `db`
    /// literal such as `-6db`.
    Db(Box<Expr>),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
}

impl Expr {
    /// The distinct slot references contained in this expression, in order.
    pub fn slots(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_slots(&mut out);
        out
    }

    fn collect_slots(&self, out: &mut Vec<String>) {
        match self {
            Expr::Num(_) | Expr::Chord(_) => {}
            Expr::Slot(name) => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            Expr::Neg(e) => e.collect_slots(out),
            Expr::Db(e) => e.collect_slots(out),
            Expr::Add(a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) | Expr::Div(a, b) => {
                a.collect_slots(out);
                b.collect_slots(out);
            }
        }
    }
}

pub fn parse_expr(source: &str, line: usize) -> Result<Expr> {
    let mut parser = Parser {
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

    fn parse_additive(&mut self) -> Result<Expr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    left = Expr::Add(Box::new(left), Box::new(right));
                }
                Some(b'-') => {
                    self.pos += 1;
                    let right = self.parse_multiplicative()?;
                    left = Expr::Sub(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = Expr::Mul(Box::new(left), Box::new(right));
                }
                Some(b'/') => {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = Expr::Div(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr> {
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
                    Ok(Expr::Neg(Box::new(inner)))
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
    fn try_signed_db(&mut self, sign: f64) -> Result<Option<Expr>> {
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
        db_to_linear(sign * value, self.line).map(|lin| Some(Expr::Num(lin)))
    }

    fn parse_primary(&mut self) -> Result<Expr> {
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
                if scan_db_unit(self.bytes, self.pos) == Some(2) {
                    self.pos += 2;
                    return Ok(Expr::Db(Box::new(inner)));
                }
                Ok(inner)
            }
            Some(b'&') => {
                self.pos += 1;
                let start = self.pos;
                let end = scan_identifier(self.bytes, start)
                    .ok_or_else(|| Error::at(self.line, "expected a slot name after '&'"))?;
                self.pos = end;
                let name = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                Ok(Expr::Slot(name))
            }
            Some(b'$') => Err(Error::at(
                self.line,
                "'$' introduces a variable that must be expanded before expression parsing",
            )),
            Some(c) if c.is_ascii_digit() || c == b'.' => self.parse_number(),
            Some(c) => Err(Error::at(
                self.line,
                format!("unexpected character '{}' in expression", c as char),
            )),
            None => Err(Error::at(self.line, "unexpected end of expression")),
        }
    }

    fn parse_number(&mut self) -> Result<Expr> {
        let value = self.scan_number()?;
        if scan_db_unit(self.bytes, self.pos) == Some(2) {
            self.pos += 2;
            return db_to_linear(value, self.line).map(Expr::Num);
        }
        Ok(Expr::Num(value))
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
}

/// Evaluate `expr` for a single step.
///
/// `resolve` maps a slot reference to its value for the current step.
/// Returning `None` from `resolve` means the slot holds a rest (`.`), which
/// propagates through the expression.
pub fn eval<F>(expr: &Expr, line: usize, resolve: &F) -> Result<Option<f64>>
where
    F: Fn(&str) -> Option<f64>,
{
    match expr {
        Expr::Num(n) => Ok(Some(*n)),
        Expr::Slot(name) => Ok(resolve(name)),
        Expr::Chord(_) => Err(Error::at(
            line,
            "a chord is only valid inside a slide target",
        )),
        Expr::Db(e) => Ok(eval(e, line, resolve)?
            .map(|v| db_to_linear(v, line))
            .transpose()?),
        Expr::Neg(e) => Ok(eval(e, line, resolve)?.map(|v| -v)),
        Expr::Add(a, b) => combine(a, b, line, resolve, |x, y| Ok(x + y)),
        Expr::Sub(a, b) => combine(a, b, line, resolve, |x, y| Ok(x - y)),
        Expr::Mul(a, b) => combine(a, b, line, resolve, |x, y| Ok(x * y)),
        Expr::Div(a, b) => combine(a, b, line, resolve, |x, y| {
            if y == 0.0 {
                Err(Error::at(line, "division by zero"))
            } else {
                Ok(x / y)
            }
        }),
    }
}

fn combine<F, G>(a: &Expr, b: &Expr, line: usize, resolve: &F, op: G) -> Result<Option<f64>>
where
    F: Fn(&str) -> Option<f64>,
    G: Fn(f64, f64) -> Result<f64>,
{
    match (eval(a, line, resolve)?, eval(b, line, resolve)?) {
        (Some(x), Some(y)) => op(x, y).map(Some),
        _ => Ok(None),
    }
}

/// The arity of the largest literal chord anywhere in `expr`, if any.
pub fn chord_len(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Chord(values) => Some(values.len()),
        Expr::Neg(e) => chord_len(e),
        Expr::Db(e) => chord_len(e),
        Expr::Add(a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) | Expr::Div(a, b) => {
            chord_len(a).or_else(|| chord_len(b))
        }
        Expr::Num(_) | Expr::Slot(_) => None,
    }
}

/// Count of literal chord nodes anywhere in `expr`.
pub fn chord_count(expr: &Expr) -> usize {
    match expr {
        Expr::Chord(_) => 1,
        Expr::Neg(e) => chord_count(e),
        Expr::Db(e) => chord_count(e),
        Expr::Add(a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) | Expr::Div(a, b) => {
            chord_count(a) + chord_count(b)
        }
        Expr::Num(_) | Expr::Slot(_) => 0,
    }
}

/// Evaluate `expr` for a single step into per-voice values.
///
/// This is the chord-aware sibling of [`eval`], used for slide targets: slot
/// references resolve to a vector (a scalar slot is a one-element vector), and
/// arithmetic broadcasts elementwise. A lone scalar can drive every lane of a
/// chord slide, while two chords of differing arity cannot be combined.
pub fn eval_voices<F>(expr: &Expr, line: usize, resolve: &F) -> Result<Option<Vec<f64>>>
where
    F: Fn(&str) -> Option<Vec<f64>>,
{
    match expr {
        Expr::Num(n) => Ok(Some(vec![*n])),
        Expr::Slot(name) => Ok(resolve(name)),
        Expr::Chord(values) => Ok(Some(values.clone())),
        Expr::Db(e) => Ok(eval_voices(e, line, resolve)?.map(|values| {
            values
                .into_iter()
                .map(|value| db_to_linear(value, line))
                .collect::<Result<Vec<_>>>()
        }).transpose()?),
        Expr::Neg(e) => Ok(eval_voices(e, line, resolve)?
            .map(|values| values.into_iter().map(|value| -value).collect())),
        Expr::Add(a, b) => voices_combine(a, b, line, resolve, |x, y| Ok(x + y)),
        Expr::Sub(a, b) => voices_combine(a, b, line, resolve, |x, y| Ok(x - y)),
        Expr::Mul(a, b) => voices_combine(a, b, line, resolve, |x, y| Ok(x * y)),
        Expr::Div(a, b) => voices_combine(a, b, line, resolve, |x, y| {
            if y == 0.0 {
                Err(Error::at(line, "division by zero"))
            } else {
                Ok(x / y)
            }
        }),
    }
}

fn voices_combine<F, G>(
    a: &Expr,
    b: &Expr,
    line: usize,
    resolve: &F,
    op: G,
) -> Result<Option<Vec<f64>>>
where
    F: Fn(&str) -> Option<Vec<f64>>,
    G: Fn(f64, f64) -> Result<f64>,
{
    let (Some(left), Some(right)) = (
        eval_voices(a, line, resolve)?,
        eval_voices(b, line, resolve)?,
    ) else {
        return Ok(None);
    };
    if left.len() == right.len() {
        left.iter()
            .zip(&right)
            .map(|(x, y)| op(*x, *y))
            .collect::<Result<Vec<_>>>()
            .map(Some)
    } else if left.len() == 1 {
        right
            .iter()
            .map(|y| op(left[0], *y))
            .collect::<Result<Vec<_>>>()
            .map(Some)
    } else if right.len() == 1 {
        left.iter()
            .map(|x| op(*x, right[0]))
            .collect::<Result<Vec<_>>>()
            .map(Some)
    } else {
        Err(Error::at(
            line,
            "cannot combine chords with different note counts",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(source: &str) -> f64 {
        let e = parse_expr(source, 1).unwrap();
        eval(&e, 1, &|_| None).unwrap().unwrap()
    }

    #[test]
    fn arithmetic() {
        assert_eq!(num("1+2*3"), 7.0);
        assert_eq!(num("(1+2)*3"), 9.0);
        assert_eq!(num("1/4"), 0.25);
        assert_eq!(num("-3+1"), -2.0);
        assert_eq!(num("2*-3"), -6.0);
        assert_eq!(num(".5*2"), 1.0);
        assert_eq!(num("10-2-3"), 5.0);
        assert_eq!(num("+4"), 4.0);
    }

    #[test]
    fn division_by_zero_is_an_error() {
        let e = parse_expr("1/0", 7).unwrap();
        let err = eval(&e, 7, &|_| None).unwrap_err();
        assert_eq!(err.line, Some(7));
    }

    #[test]
    fn slot_values_resolve() {
        let e = parse_expr("&a+&b", 1).unwrap();
        let v = eval(&e, 1, &|name| match name {
            "a" => Some(2.0),
            "b" => Some(3.0),
            _ => None,
        })
        .unwrap();
        assert_eq!(v, Some(5.0));
    }

    #[test]
    fn rest_propagates() {
        let e = parse_expr("&a+1", 1).unwrap();
        let v = eval(&e, 1, &|_| None).unwrap();
        assert_eq!(v, None);
    }

    #[test]
    fn slot_names_are_unrestricted() {
        assert_eq!(
            parse_expr("&abcd", 1).unwrap(),
            Expr::Slot("abcd".to_string())
        );
        assert_eq!(
            parse_expr("&A_much_longer_name9", 1).unwrap(),
            Expr::Slot("A_much_longer_name9".to_string())
        );
        let e = parse_expr("&a+&b", 1).unwrap();
        assert_eq!(e.slots(), vec!["a", "b"]);
        // Dotted identifiers scan the full dotted name and stop before `+`.
        assert_eq!(parse_expr("&o1.env+1", 1).unwrap().slots(), vec!["o1.env"]);
        assert!(parse_expr("&.a", 1).is_err());
        assert!(parse_expr("&a.", 1).is_err());
    }

    #[test]
    fn missing_slot_name_is_rejected() {
        assert!(parse_expr("&", 1).is_err());
        assert!(parse_expr("&+1", 1).is_err());
    }

    #[test]
    fn variables_are_not_parsed_here() {
        assert!(parse_expr("$a", 1).is_err());
    }

    #[test]
    fn voice_evaluation_broadcasts_across_chords() {
        let e = parse_expr("&c+1", 1).unwrap();
        let v = eval_voices(&e, 1, &|name| match name {
            "c" => Some(vec![1.0, 2.0, 3.0]),
            _ => None,
        })
        .unwrap();
        assert_eq!(v, Some(vec![2.0, 3.0, 4.0]));

        // A one-element (scalar) operand broadcasts over every lane.
        let e = parse_expr("&s*&c", 1).unwrap();
        let v = eval_voices(&e, 1, &|name| match name {
            "s" => Some(vec![2.0]),
            "c" => Some(vec![1.0, 2.0]),
            _ => None,
        })
        .unwrap();
        assert_eq!(v, Some(vec![2.0, 4.0]));

        // Mismatched chord arities are an error.
        let e = parse_expr("&a+&b", 1).unwrap();
        assert!(eval_voices(&e, 1, &|name| match name {
            "a" => Some(vec![1.0, 2.0]),
            "b" => Some(vec![1.0, 2.0, 3.0]),
            _ => None,
        })
        .is_err());
    }

    #[test]
    fn scalar_eval_rejects_chords_and_chord_len_finds_them() {
        let chord = Expr::Chord(vec![1.0, 2.0]);
        assert!(eval(&chord, 1, &|_| None).is_err());
        assert_eq!(chord_len(&chord), Some(2));
        assert_eq!(
            chord_len(&Expr::Add(
                Box::new(Expr::Num(1.0)),
                Box::new(Expr::Chord(vec![1.0, 2.0, 3.0])),
            )),
            Some(3)
        );
        assert_eq!(chord_len(&Expr::Num(1.0)), None);
    }

    #[test]
    fn rejects_trailing_garbage() {
        assert!(parse_expr("1+2)", 1).is_err());
        assert!(parse_expr("1 2", 1).is_err());
    }

    #[test]
    fn db_suffix_literals_are_case_insensitive() {
        for suffix in ["db", "dB", "Db", "DB"] {
            assert_eq!(num(&format!("0{suffix}")), 1.0);
            assert_eq!(num(&format!("20{suffix}")), 10.0);
        }
        assert!((num("-20db") - 0.1).abs() < 1e-15);
        assert!((num("-6db") - 10f64.powf(-0.3)).abs() < 1e-15);
        assert!((num("+6db") - 10f64.powf(0.3)).abs() < 1e-15);
        assert!((num("-.5db") - 10f64.powf(-0.025)).abs() < 1e-15);
    }

    #[test]
    fn db_sign_precedence() {
        assert!(num("-6db") > 0.0);
        assert!(num("-(6db)") < 0.0);
        assert!(num("-(-6db)") < 0.0);
        assert!(num("--6db") < 0.0);
        assert!((num("1-6db") - (1.0 - 10f64.powf(0.3))).abs() < 1e-12);
        assert!((num("1+-6db") - (1.0 + 10f64.powf(-0.3))).abs() < 1e-12);
        assert!((num("2*-6db") - 2.0 * 10f64.powf(-0.3)).abs() < 1e-12);
        // Postfix `(expr)db` matches the signed literal form.
        assert_eq!(num("(-6)db"), num("-6db"));
    }

    #[test]
    fn db_errors_are_reported() {
        assert!(parse_expr("10000db", 1).is_err());
        assert!(parse_expr("+10000db", 1).is_err());
        // Postfix folds at evaluation time.
        let e = parse_expr("(10000)db", 1).unwrap();
        assert!(eval(&e, 1, &|_| None).is_err());
        // Invalid trailing identifiers are parse errors.
        for source in ["6dba", "6db2", "6d", "6db.5"] {
            assert!(parse_expr(source, 1).is_err(), "{source}");
        }
    }
}
