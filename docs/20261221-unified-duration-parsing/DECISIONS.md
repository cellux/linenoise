# Decisions

This file records the design decisions that shape the implementation of this
milestone.

## Rules

- Deliberately separate from [`PHASES.md`](./PHASES.md) (ordered work) and
  [`DIARY.md`](./DIARY.md) (append-only progress log):
  - A **phase** is finished and then never changes.
  - A **decision** stays in force and is referenced by several phases until it
    is explicitly superseded.
  - `DIARY.md` records *that* a decision was resolved, not the decision itself.
- Decisions are never deleted. When a decision changes, mark the old one
  `superseded by Dn` and add a new decision entry.

## D1 — One shared unit lexer and converter

`scan_duration_unit` and `to_seconds` live in `src/params.rs` and are used by
both `TimedParser` (typed durations) and `signal_expr::Parser` (modulated
durations). The unit matches only when the following byte is not an
identifier/numeric continuation byte, so `10msx`, `10m`, `5s1`, and `1/8b.5`
fail consistently. This removes the previous duplicated lexers.

## D2 — `N/D<unit>` is a tight primary; `ApplyUnit` and `DivDurLit` carry the rest

`N/D<unit>` with no whitespace around `/` or before the unit folds directly
into `TimedExpr::Dur`/`RawSignalExpr::Num`, so it binds tighter than `*` and `/`.
`(expr)<unit>` becomes `ApplyUnit` (params) or a `Mul` by the unit's seconds
(signals); `left / N<unit>` becomes `DivDurLit`. A numeric `DivDurLit` left
side yields a duration; a duration left side yields a dimensionless number.
`divide` also accepts `Dur / Dur -> Num`. `dur * dur`, `dur + num`, and a unit
applied to a duration stay compile errors, and `1/(4b)`/`1/2/4b` stay
`number / duration` errors because they do not start with a bare unsigned
number after `/`.

## D3 — `parse_duration_seconds` is exactly `parse_timed_expr` + `eval_timed`

The old whole-string suffix-stripping fallback is removed. Scalar DSP durations,
`lfo period`, `bus tail`, and `@bus tail` therefore get the same compound
fraction support as `step`/`dur`/`env`, and malformed mixed-type expressions
such as `1+1/2b` are rejected instead of being read as `(1 + 1/2) * b`.

## D4 — `signal_expr` tracks `is_dur` per node and keeps unitless numbers as seconds

A private `ParsedExpr { expr, is_dur }` threads through the parser. Duration
mode is active only when `duration_bpm` is `Some`; ordinary signal expressions
are unchanged (`is_dur` is always `false`). Additive mixing of unitless
numbers/signals with durations remains allowed because unitless numbers mean
seconds there. Multiplicative and division nodes enforce the explicit-unit
checks (`dur * dur`, `num / (dur)`, `(dur)<unit>`).

## D5 — Constant-folding preserves the static `delay` path

`(expr)/N<unit>` in signal mode is emitted as
`Mul(Div(expr, N), to_seconds(1, unit, bpm))`, so `const_mod_value` still folds
expressions like `delay time=(1+2)/4b` to an exact constant and selects the
tight static buffer/linear-interpolation path. The acceptance test asserts
`(1+2)/4b` is bit-identical to `0.75b` and fails `max=100ms` validation exactly
like the literal.
