# Unified Duration Parsing (`1/8b`, `(expr)/N<unit>`, `(expr)<unit>`, and `dur / dur`)

## 1. Objective

Unify duration parsing across every duration-accepting construct in Linenoise so
musical fraction notation (`1/8b`, `3/16b`, `1/2s`, `5/2ms`), expression-scaled
fractions (`(1+2)/4b`, `&n/4b`), postfix-unit parenthesized expressions
(`(1+2)b`, `((1+2)/4)b`), and dimensionless duration ratios (`1s/1b`,
`(1b+0.5s)/2b`) behave consistently everywhere:

1. **Extend `TimedExpr` (`src/params.rs`) with unified duration literal, postfix-unit, and fraction-division parsing, plus `dur / dur -> number`:**
   - Recognize `N/D<unit>` literals (`1/8b`, `3/16b`, `1/2s`, `5/2ms`, `1.5/2b`, `.5/2s`) as tightly-bound duration primary atoms (no whitespace around `/` or before `<unit>`).
   - Recognize postfix units on parenthesized expressions (`(1+2)b`, `((1+2)/4)b`, `(&a+1)ms`) via `TimedExpr::ApplyUnit`.
   - Recognize multiplicative division by an unparenthesized `N<unit>` literal (`left / N<unit>`) via `TimedExpr::DivDurLit`:
     - When `left` evaluates to `TimedValue::Num(x)`, yield `TimedValue::Dur(to_seconds(x / N, unit, bpm))` (so `(1+2)/4b`, `&n/4b`, `2*3/4b` all work).
     - When `left` evaluates to `TimedValue::Dur(d)`, yield `TimedValue::Num(d / to_seconds(N, unit, bpm))` (so `1s/4b` and `(1b+0.5s)/2b` compute dimensionless ratios).
   - Add `(TimedValue::Dur(x), TimedValue::Dur(y)) -> TimedValue::Num(x / y)` to `divide` (checking `y == 0.0` for division by zero), while continuing to reject `number / duration` when the divisor is not an unparenthesized `N<unit>` literal (e.g., `1/(4b)`, `1/(2*1b)`, `1/2/4b`).
   - Keep `dur * dur`, `dur + num`, `dur - num`, and applying a unit to an already-duration value (e.g., `(1b)b`) as compile errors.
2. **Simplify `parse_duration_seconds` (`src/params.rs`) onto `parse_timed_expr`:**
   - Remove the ad-hoc whole-string suffix-stripping fallback in `parse_duration_seconds` and delegate directly to `parse_timed_expr` + `eval_timed`.
   - This gives `lfo period`, `bus tail`, `@bus tail`, and all scalar DSP duration parameters (`compress attack`/`release`, `delay max`/`spread`, `chorus delay`, `reverb predelay`, `limit release`/`lookahead`, `gate attack`/`hold`/`release`, `slew rise`/`fall`, `follow attack`/`release`, `comb max`, `allpass max`) full compound fraction support (`1/8b+1/16b`, `(1+2)/4b`, `(1+2)b`) while rejecting ambiguous forms like `1+1/2b` that the old fallback accidentally turned into `1.5b`.
3. **Align `parse_duration_signal_expr` (`src/signal_expr.rs`) with the same duration rules:**
   - Share duration unit scanning and conversion helpers with `src/params.rs`.
   - Track a compile-time `is_dur: bool` flag in `signal_expr::Parser` (active when `duration_bpm.is_some()`) so modulated DSP duration parameters (`delay time`, `comb time`, `allpass time`, `reverb decay`, `haas time`) support the exact same `N/D<unit>`, `(expr)<unit>`, and `left / N<unit>` semantics—and enforce the same explicit-unit rejections (`dur * dur`, `num / (dur)`, `(dur)<unit>`, and `1/2/4b`)—while continuing to treat unitless numbers and signals as seconds (e.g., `~lfo*0.005`, `0.25`, `1/2`, `0.1+4ms`).
4. **Update diagnostics, doc comments, tests, and documentation:**
   - Update `step` and `dur` unit-missing error messages in `src/eval/command.rs` to list `'b', 's', or 'ms'` consistently.
   - Update outdated doc comments in `src/params.rs` and `src/signal_expr.rs`.
   - Update existing unit tests and add thorough unit, evaluator, and CLI tests covering every duration site and edge case.
   - Update `README.md` (Chapters 3, 5, 7, and 9) to reflect the unified duration grammar and `dur / dur -> number`.

Scope boundaries:
- **Public AST note:** `params` is `pub mod params` in `src/lib.rs`, so adding `TimedExpr::ApplyUnit` and `TimedExpr::DivDurLit` extends the public `TimedExpr` enum (no external callers outside the crate exist in the workspace).
- **Precedence and whitespace note (`N/D<unit>` as a tight primary atom):** Because `N/D<unit>` (with no whitespace around `/` or before `<unit>`) is parsed as a single primary duration literal, it binds tighter than `*` and `/`:
  - `1b/1/8b` parses as `1b / (1/8b)` = `Num(8.0)`, and `1b*1/8b` parses as `1b * (1/8b)` (`dur * dur` error).
  - `1/2/4b` parses as `1 / (2/4b)` and is rejected as `number / duration` in both `parse_timed_expr` and `parse_duration_signal_expr` (write `(1/2)/4b` or `1/8b` instead).
  - `~glide<1/8b` binds `1/8b` as a single slide target without needing parentheses.
  - Because `.ln` values are whitespace-free, spaces never appear inside real score expressions; in direct parser API calls, spaces around `/` bypass the tight `N/D<unit>` primary and fall through to left-associative multiplicative `DivDurLit` (e.g., `1 / 2 / 4b` parses as `(1 / 2) / 4b` = `1/8b`).
- **Intentional behavior changes:**
  1. `1/1b` (and `N/D<unit>` in general) is now a valid duration literal in `parse_timed_expr` rather than a `number / duration` error; explicit `1/(1b)` remains a `number / duration` error.
  2. `dur / dur` (e.g., `1s/1b`, `1b/2b`, `1b/1/8b`, `1b/(1/8b)`) now yields a dimensionless `TimedValue::Num` instead of an error.
  3. In `parse_duration_seconds`, malformed mixed-type expressions like `1+1/2b` (which previously succeeded as `(1 + 1/2) * b` via the whole-string suffix fallback) are now rejected as `number + duration`, while `(1+1/2)b`, `1b+1/2b`, `1/8b+1/16b`, and `(1+2)/4b` all succeed.
  4. In `parse_duration_signal_expr`, `1b*1b`, `1b*1/8b`, `1/(4b)`, `1/(1+2)b`, `1/2/4b`, and `(1b)b` are now compile errors instead of silently evaluating as untyped seconds.
- **Out of scope:** Introducing a `1/time` (frequency / Hz) dimension for `rate`/`freq` parameters (so `1/(4b)` remains an error), adding duration units to non-duration numeric parameters (`bpm`, `amp`, `pitch`, `transpose`, `degree`, `tie`), or allowing whitespace between a number/parenthesis and its unit suffix.

---

## 2. Shared Duration Unit Helper (`src/params.rs`)

Extract two small `pub(crate)` helpers in `src/params.rs` so `TimedParser` and
`signal_expr::Parser` share identical unit lexing and conversion:

- `pub(crate) fn scan_duration_unit(bytes: &[u8], pos: usize) -> Option<(Unit, usize)>`:
  - Matches `ms` (2 bytes, `Unit::Milliseconds`), `s` (1 byte, `Unit::Seconds`),
    or `b` (1 byte, `Unit::Beats`) at `pos`, **only** when the byte immediately
    after the unit is **not** an identifier/numeric continuation byte
    (`c.is_ascii_alphanumeric() || c == b'_' || c == b'.'`).
  - Examples:
    - `10ms+1s` -> `Some((Unit::Milliseconds, 2))`
    - `10ms:exp` -> `Some((Unit::Milliseconds, 2))`
    - `10msx`, `10m`, `5s1`, `1/8b.5` -> `None`
- `pub(crate) fn to_seconds(amount: f64, unit: Unit, bpm: f64) -> f64`:
  - `Unit::Beats => amount * 60.0 / bpm`
  - `Unit::Seconds => amount`
  - `Unit::Milliseconds => amount * 0.001`

When a numeric literal or a closing `)` is followed by an ASCII alphabetic byte
that does not form a valid unit via `scan_duration_unit`:
- After a numeric literal (e.g., `10m`, `5x`, `1/8x`, `10msx`), return a clear
  compile error (`Error::at(line, "invalid duration unit after number")`).
- After `)` (e.g., `(1+2)x`, `(1+2)m`), return a clear compile error
  (`Error::at(line, "invalid duration unit after ')'")`).
  *(Non-alphabetic characters after `)` like `+`, `-`, `*`, `/`, `)`, or EOF
  leave the parenthesized expression unitless.)*

---

## 3. Unified `TimedExpr` Grammar and Evaluator (`src/params.rs`)

### 3.1 AST Extensions

Extend `TimedExpr` with two variants:

```rust
pub enum TimedExpr {
    Num(f64),
    Dur(f64, Unit),
    Slot(String),
    ApplyUnit(Box<TimedExpr>, Unit),
    DivDurLit(Box<TimedExpr>, f64, Unit),
    Neg(Box<TimedExpr>),
    Add(Box<TimedExpr>, Box<TimedExpr>),
    Sub(Box<TimedExpr>, Box<TimedExpr>),
    Mul(Box<TimedExpr>, Box<TimedExpr>),
    Div(Box<TimedExpr>, Box<TimedExpr>),
}
```

Update `TimedExpr::collect_slots` to recurse into `ApplyUnit(inner, _)` and
`DivDurLit(left, _, _)`, ensuring slots inside `(&a+1)b` or `(&a+1)/4b` are
included in `CommandRecipe::note_count()` and slot resolution.

### 3.2 Parser Rules (`TimedParser`)

1. **Numeric primary (`parse_number`):**
   - Scan an unsigned decimal number `num1`.
   - If `scan_duration_unit` matches `(unit, consumed)`: advance `consumed`
     bytes and return `TimedExpr::Dur(num1, unit)`.
   - If the next byte is ASCII alphabetic (`c.is_ascii_alphabetic()`): return
     `Err(Error::at(line, "invalid duration unit after number"))`.
   - Otherwise, check for the tight `N/D<unit>` primary shorthand when the next
     byte is `b'/'` (no whitespace skipping before `/` or `D`):
     - Save `slash = self.pos`, consume `'/'`.
     - If the next byte starts a number (`c.is_ascii_digit() || c == b'.'`),
       attempt to scan `num2`.
     - If `scan_duration_unit` matches `(unit, consumed)` immediately after
       `num2`:
       - If `num2 == 0.0`, return `Err(Error::at(line, "division by zero"))`.
       - Advance `consumed` bytes and return
         `TimedExpr::Dur(num1 / num2, unit)`.
     - Otherwise restore `self.pos = slash` and return `TimedExpr::Num(num1)`.
       *(If `num2` had a bad unit like `1/8x`, backtracking lets
       `parse_multiplicative` parse `/ 8x`, where `parse_number` on `8x`
       immediately reports `"invalid duration unit after number"`.)*
2. **Parenthesized primary (`'(' additive ')'`):**
   - After consuming `')'`, check immediately (without skipping whitespace) for
     a postfix unit:
     - If `scan_duration_unit` matches `(unit, consumed)`: advance `consumed`
       and wrap `inner` in `TimedExpr::ApplyUnit(Box::new(inner), unit)`.
     - Else if the immediately following byte is ASCII alphabetic: return
       `Err(Error::at(line, "invalid duration unit after ')'"))`.
     - Otherwise return `inner`.
3. **Multiplicative division (`parse_multiplicative`):**
   - On `b'/'`, after skipping whitespace, check whether the right-hand operand
     is an unparenthesized `N<unit>` literal (`try_parse_bare_dur_literal`):
     - Only when the current byte starts an unsigned number
       (`c.is_ascii_digit() || c == b'.'`), save `pos`, scan `denom`, and check
       `scan_duration_unit`:
       - If a unit `(unit, consumed)` matches right after `denom`:
         - If `denom == 0.0`, return `Err(Error::at(line, "division by zero"))`.
         - Advance `consumed` bytes and set
           `left = TimedExpr::DivDurLit(Box::new(left), denom, unit)`.
       - Otherwise restore `pos` and fall through to normal
         `let right = self.parse_unary()?; left = TimedExpr::Div(Box::new(left), Box::new(right));`.
   - Resulting behavior:
     - `1/8b` folds into `Dur(0.125, Beats)` at the primary level, so
       `1b/1/8b` parses as `Div(Dur(1b), Dur(0.125b)) = Num(8.0)`,
       `1b*1/8b` parses as `Mul(Dur(1b), Dur(0.125b))` (`dur * dur` error), and
       `1/2/4b` parses as `Div(Num(1), Dur(0.5b))` (`number / duration` error).
     - `(1+2)/4b`, `(1/2)/4b`, `&n/4b`, and `2*3/4b` hit `DivDurLit` with a
       `Num` left-hand side and evaluate to `Dur`.
     - `1s/4b` and `(1b+0.5s)/2b` hit `DivDurLit` with a `Dur` left-hand side
       and evaluate to `Num` (`dur / dur`).
     - `1/(4b)` and `1/-8b` do not start with a bare unsigned number after `/`,
       so they fall through to `Div` and are rejected as `number / duration`.

### 3.3 Evaluation Rules (`eval_timed`)

- `TimedExpr::ApplyUnit(inner, unit)`:
  - `None => Ok(None)`
  - `Some(TimedValue::Num(n)) => Ok(Some(TimedValue::Dur(to_seconds(n, *unit, bpm))))`
  - `Some(TimedValue::Dur(_)) => Err(Error::at(line, "invalid duration arithmetic: cannot apply a unit to a duration"))`
- `TimedExpr::DivDurLit(left, denom, unit)`:
  - If `*denom == 0.0`, return `Err(Error::at(line, "division by zero"))`.
  - Evaluate `left`:
    - `None => Ok(None)`
    - `Some(TimedValue::Num(x)) => Ok(Some(TimedValue::Dur(to_seconds(x / *denom, *unit, bpm))))`
    - `Some(TimedValue::Dur(d)) =>`:
      compute `let rhs = to_seconds(*denom, *unit, bpm);` (guarded against
      `rhs == 0.0`) and return `Ok(Some(TimedValue::Num(d / rhs)))`.
- `divide(left, right, line)`:
  - `(TimedValue::Num(x), TimedValue::Num(y))` -> `Num(x / y)` (check `y == 0.0`)
  - `(TimedValue::Dur(x), TimedValue::Num(y))` -> `Dur(x / y)` (check `y == 0.0`)
  - `(TimedValue::Dur(x), TimedValue::Dur(y))` -> `Num(x / y)` (check `y == 0.0`)
  - `(TimedValue::Num(_), TimedValue::Dur(_))` ->
    `Err(Error::at(line, "invalid duration arithmetic: a number cannot be divided by a duration"))`

### 3.4 Simplify `parse_duration_seconds` (`src/params.rs`)

Replace the current fallback implementation of `parse_duration_seconds` with:

```rust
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
```

### 3.5 `parse_duration_curve`, Diagnostics, and Doc Comments

- `parse_duration_curve` (`src/params.rs`) already splits at the rightmost `:`
  and passes the left half to `parse_timed_expr`, so `1/8b:exp`, `(1+2)/4b:lin`,
  `(1+2)ms:exp`, and `1/8b+1/16b:exp` work automatically in `env`/`adsr` and
  `slide`, and `hold=1/8b` works automatically in `env`/`adsr`.
- Update the unit-missing error messages in `CommandRecipe::step_at` and
  `CommandRecipe::duration_at` (`src/eval/command.rs`) from
  `"with a 'b' or 's' unit"` to `"with a 'b', 's', or 'ms' unit"`.
- Update outdated doc comments in `src/params.rs` (module header lines 9–12,
  `TimedExpr` lines 269–271, `parse_duration_seconds` lines 646–649) and
  `src/signal_expr.rs` (`parse_duration_signal_expr` lines 110–113).

---

## 4. Align `parse_duration_signal_expr` (`src/signal_expr.rs`)

In `src/signal_expr.rs`, `Parser` handles both ordinary signal expressions
(`duration_bpm: None`) and modulated DSP duration expressions
(`duration_bpm: Some(bpm)` — used by `delay time`, `comb time`, `allpass time`,
`reverb decay`, `haas time`).

### 4.1 Internal Dimension Tracking and Explicit-Unit Checks

Introduce a private helper struct inside `src/signal_expr.rs`:

```rust
struct ParsedExpr {
    expr: RawSignalExpr,
    /// True when this subexpression carries an explicit duration unit (`b`/`s`/`ms`).
    /// Always `false` when `duration_bpm` is `None`.
    is_dur: bool,
}
```

Update `Parser` methods to return `Result<ParsedExpr>` (with `finish` returning
`Ok(parsed.expr)`):

- **Numeric literals (`parse_duration_atom`):**
  - Replace local `duration_unit` / `unit_end` / `followed_by_identifier` with
    `crate::params::scan_duration_unit` and `crate::params::to_seconds`.
  - `N<unit>` -> `ParsedExpr { expr: Num(to_seconds(n, unit, bpm)), is_dur: true }`.
  - `N/D<unit>` (no whitespace around `/`) -> check `D == 0.0` ->
    `ParsedExpr { expr: Num(to_seconds(n / d, unit, bpm)), is_dur: true }`.
    *(Staying in `parse_duration_atom` keeps `N/D<unit>` as a tight primary atom
    matching `TimedParser` and keeps `~glide<1/8b` working without parens.)*
  - Plain `N` -> `ParsedExpr { expr: Num(n), is_dur: false }`.
  - Invalid unit after number -> `Err(Error::at(line, "invalid duration unit after number"))`.
- **Parenthesized primary (`'(' additive ')'`):**
  - When `duration_bpm` is `Some(bpm)`, check immediately after `')'` (no
    whitespace skipping):
    - If `scan_duration_unit` matches `(unit, consumed)`:
      - If `inner.is_dur`, return
        `Err(Error::at(line, "invalid duration arithmetic: cannot apply a unit to a duration"))`.
      - Advance `consumed` bytes and return
        `ParsedExpr { expr: RawSignalExpr::Mul(Box::new(inner.expr), Box::new(RawSignalExpr::Num(to_seconds(1.0, unit, bpm)))), is_dur: true }`.
    - Else if the next byte is ASCII alphabetic:
      return `Err(Error::at(line, "invalid duration unit after ')'"))`.
- **Multiplicative `*` and `/` (`parse_multiplicative`):**
  - On `b'*'`:
    - When `duration_bpm.is_some()` and `left.is_dur && right.is_dur`, return
      `Err(Error::at(line, "invalid duration arithmetic: a duration cannot be multiplied by a duration"))`
      (rejects `1b*1b` and `1b*1/8b`, matching `TimedParser`).
    - Otherwise `is_dur = left.is_dur || right.is_dur`.
  - On `b'/'`:
    - When `duration_bpm` is `Some(bpm)`, first check for an unparenthesized
      `N<unit>` literal (`try_parse_bare_dur_literal`) exactly as in
      `TimedParser`:
      - If `(denom, unit)` matches:
        - If `denom == 0.0`, return `Err(Error::at(line, "division by zero"))`.
        - If `!left.is_dur`:
          `RawSignalExpr::Mul(Box::new(RawSignalExpr::Div(Box::new(left.expr), Box::new(RawSignalExpr::Num(denom)))), Box::new(RawSignalExpr::Num(to_seconds(1.0, unit, bpm))))`
          with `is_dur: true`.
          *(Note: `const_mod_value` in `src/eval/compile.rs` constant-folds
          `Num`/`Add`/`Sub`/`Mul`/`Div`, so `(1+2)/4b` constant-folds to exact
          seconds and keeps `delay`'s static linear-read fast path.)*
        - If `left.is_dur`:
          `RawSignalExpr::Div(Box::new(left.expr), Box::new(RawSignalExpr::Num(to_seconds(denom, unit, bpm))))`
          with `is_dur: false`.
    - For general `Div(left, right)` (when `try_parse_bare_dur_literal` did not
      match, e.g., `1/(4b)`, `1/(1+2)b`, `1/2/4b`, `1b/1/8b`, `1/2`, `1/~lfo`):
      - When `duration_bpm.is_some()` and `!left.is_dur && right.is_dur`, return
        `Err(Error::at(line, "invalid duration arithmetic: a number cannot be divided by a duration"))`
        (rejects `1/(4b)`, `1/(1+2)b`, and `1/2/4b`, matching `TimedParser` and
        preventing `1/2/4b` from silently producing `4.0s`).
      - Otherwise `is_dur = left.is_dur && !right.is_dur` (so `dur / dur`
        yields `is_dur = false`, `dur / num` yields `is_dur = true`, and
        `num / num` yields `is_dur = false`).
- **Additive `+` and `-`, and other nodes:**
  - `Add(a, b)` / `Sub(a, b)` -> `is_dur: a.is_dur || b.is_dur`. *(Additive
    mixing of unitless numbers/signals with durations remains allowed in
    modulated duration expressions—e.g., `0.1+4ms`, `~lfo*0.005+1/8b`—because
    unitless numbers represent seconds in modulated DSP durations.)*
  - `Slot`, `Signal`, `VoicePitch`, `VoiceAmp`, `Tap` -> `is_dur: false`.
  - `Slide { target }` -> `is_dur: target.is_dur`.
  - `Neg(e)` -> `e.is_dur`.
- **Non-duration mode (`duration_bpm: None`):**
  - `parse_signal_expr` behavior is 100% unchanged (`is_dur` is always `false`,
    no duration units are scanned, and none of the duration checks fire).

### 4.2 `Slide` Targets in Duration Mode

- `~glide<1/8b`: `1/8b` parses in `parse_duration_atom` -> single `Num(0.0625)`
  target (`is_dur = true`), working without parentheses.
- `~glide<(1+2)b`: `(1+2)b` is a single parenthesized primary (`is_dur = true`),
  working without extra parentheses.
- `~glide<((1+2)/4b)`: parenthesized compound target produces
  `Mul(Div(Add(1, 2), 4), unit_mult)`, accepted by `to_scalar_expr`.
- `~glide<(1+2)/4b`: parses as `(~glide<(1+2)) / 4b`; since `~glide<(1+2)` has
  `is_dur: false`, `/ 4b` scales it to `((~glide<3) / 4) * 1b` (`is_dur = true`).
- `~glide<1/8b/2b`: `~glide<1/8b` has `is_dur = true`, so `/ 2b` produces the
  dimensionless ratio `(~glide<1/8b) / 2b` (`is_dur = false`).
- `~glide<1/8x`: `1/8x` backtracks to `/`, and `8x` fails with
  `"invalid duration unit after number"`.

---

## 5. Documentation Updates (`README.md`)

Update `README.md` across every chapter that describes duration syntax:

- **Chapter 3 (`Typed Durations, step, and dur`):**
  - Replace the two-grammar split ("Typed duration expressions vs. Fraction-shorthand durations") with the unified duration grammar: `N/D<unit>`, `(expr)/N<unit>`, `(expr)<unit>`, and `dur / dur -> number` work consistently across `step`, `dur`, `env`/`adsr`/`slide` (including `1/8b:exp`), `lfo period`, `bus`/`@bus` `tail`, scalar DSP durations, and modulated DSP durations.
  - Explain clearly that `N/D<unit>` binds tightly as a duration literal (`1b/1/8b = 8`, `1b*1/8b` is `dur * dur`, `1/2/4b` is rejected as `1/(2/4b)` — write `(1/2)/4b`), and that `1/(4b)` remains a `number / duration` error.
- **Chapter 5 (`Low-Frequency Oscillators (lfo)`):**
  - Update the `period` bullet so it refers to the unified duration grammar rather than contrasting "typed durations and `N/D<unit>` shorthand".
- **Chapter 7 (`Modulated Durations`):**
  - Note that modulated durations share the exact same `N/D<unit>`, `(expr)/N<unit>`, `(expr)<unit>`, and explicit-unit checks (`dur * dur`, `num / (dur)`, `(dur)<unit>`) as all other duration parameters, while allowing unitless numbers and signals to represent seconds (e.g., `~lfo*0.005`, `0.1+4ms`).
- **Chapter 9 (`Defining Mix Strips (@NAME:)`):**
  - Simplify the `tail=DURATION` note (no longer needs to call out `N/D<unit>` as a special exception).

---

## 6. Acceptance Criteria & Test Plan

All existing tests (`cargo test`) must pass (updating only the single `1/1b`
assertion in `src/params.rs` to `1/(1b)`), plus new tests verifying:

1. **Unit tests in `src/params.rs`:**
   - `parse_timed_expr` + `eval_timed`:
     - `1/8b`, `3/16b`, `1/2s`, `5/2ms`, `1/1b`, `1.5/2b`, `.5/2s`, `-1/8b`
     - Compound arithmetic: `1/8b+1/16b`, `1/8b*3`, `3*1/8b`, `1/8b/2`, `1b+1/8b`, `(1/2)/4b`
     - Expression fractions & postfix units: `(1+2)/4b`, `(1+2)b`, `((1+2)/4)b`, `(&a+1)/4b`, `(&a+1)b`, `&n/4b`
     - `TimedExpr::slots()` finds slots inside `(&a+1)/4b` and `(&a+1)b`
     - `dur / dur -> number`: `1s/1b` (`2.0` at 120 BPM), `1b/2b` (`0.5`), `1b/1/8b` (`8.0`), `1b/(1/8b)` (`8.0`), `(1b+0.5s)/2b` (`1.0`), `(1s/1b)*100ms` (`0.2s`)
     - Rest propagation through `ApplyUnit` and `DivDurLit`
     - Errors: `1/(4b)`, `1/(1b)`, `1/(2*1b)`, `1/-8b`, `1/2/4b` (`number / duration`), `1b*1/8b` and `1b*1b` (`dur * dur`), `1+1/8b` (`num + dur`), `(1b)b` (unit on duration), `1/0b`, `(1+2)/0b`, `1b/0s`, `10m`, `1/8x`, `(1+2)x`, `10msx`
   - `parse_duration_curve`: `1/8b:exp`, `(1+2)/4b:lin`, `1/8b+1/16b:exp`, `(1+2)ms:exp`
   - `parse_duration_seconds`: `1/8b`, `(1+2)/4b`, `(1+2)b`, `1/8b+1/16b`, `(1s/1b)*50ms`; rejects `1+1/2b`, `1s/1b` (dimensionless), `1/(4b)`, `1/2/4b`, `&a/4b` (sequence)
2. **Unit tests in `src/signal_expr.rs`:**
   - Add a small test-only constant evaluator over `RawSignalExpr` and assert
     exact numeric values (at `bpm = 120.0`) for:
     - `1/8b` (`0.0625`), `(1+2)/4b` (`0.375`), `(1+2)b` (`1.5`),
       `((1+2)/4)b` (`0.375`), `(1/2)/4b` (`0.0625`), `1s/4b` (`0.5`),
       `(1s/4b)*1b` (`0.25`), `1b/1/8b` (`8.0`), `0.1+4ms` (`0.104`)
   - Non-constant forms: `(1+2)/4b+~lfo*4ms`, `~lfo/4b`, `~lfo*0.005`, `0.25`, `1/2`
   - Slide targets: `~glide<1/8b`, `~glide<(1+2)b`, `~glide<(1+2)/4b`,
     `~glide<((1+2)/4b)`, `~glide<1/8b/2b` (verifying `Slide` `is_dur`
     propagation), and `~glide<1/8x` (error)
   - Errors: `1/0b`, `(1+2)/0b`, `1/(4b)`, `1/(1+2)b`, `1/2/4b`, `1b*1b`,
     `1b*1/8b`, `(1b)b`, `5x`, `1/8x`, `(1+2)x`
3. **Evaluator & end-to-end tests in `src/eval/tests.rs` and `tests/cli.rs`:**
   - `step=1/8b`, `step=(1+2)/4b`, `dur=3/16b`, `dur=1/8b*&d`, `dur=(1s/1b)*1/4b`
   - `env attack=1/16b:exp hold=1/8b decay=3/8b:exp sustain=0.5 release=(1+1)/4b:lin`
   - `slide dur=1/8b:exp`
   - `lfo period=1/4b+1/8b`, `bus tail=1/2b+250ms`, `@verb: tail=(1+1)/2s`
   - Constant-folding verification for `delay time=(1+2)/4b`:
     - Assert rendered samples of `delay time=(1+2)/4b` are bit-identical to `delay time=0.75b`.
     - Assert `delay time=(1+2)/4b max=100ms` (at 120 BPM, where `0.75b = 375ms > 100ms`) fails at compile time with `delay 'max' must be at least 'time'` (proving `const_mod_value` folded it and selected `DelayMode::Static`).
   - Modulated form: `delay time=(1+2)/4b+~lfo*4ms` renders cleanly.
   - Rejections: `step=1/(4b)`, `step=1/2/4b`, `step=1s/1b` (dimensionless), `dur=1+1/2b`, `lfo period=1+1/2b`, `delay time=1/2/4b`, `delay time=1b*1b`.
4. **Documentation & cleanliness check:**
   - `cargo test` passes with zero warnings, and `README.md` accurately describes the unified duration syntax across Chapters 3, 5, 7, and 9.
