# Phases

This file turns [`PLAN.md`](./PLAN.md) (the milestone specification) into an
ordered set of implementable, independently testable phases.

Progress is recorded separately in the append-only [`DIARY.md`](./DIARY.md);
design decisions that stay in force across phases live in
[`DECISIONS.md`](./DECISIONS.md).

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Shared unit helpers and `TimedExpr` AST — DONE

`PLAN.md` §2 and §3.1.

- `src/params.rs`: add `pub(crate) fn scan_duration_unit(bytes, pos)` (the
  `ms`/`s`/`b` lexer with the continuation-byte guard) and promote the existing
  beat conversion to `pub(crate) fn to_seconds(amount, unit, bpm)`.
- Extend `TimedExpr` with `ApplyUnit(Box<TimedExpr>, Unit)` and
  `DivDurLit(Box<TimedExpr>, f64, Unit)`, and recurse into both from
  `collect_slots` so `(&a+1)b` and `(&a+1)/4b` report their slots.

## P2 — Unified `TimedParser` grammar — DONE

`PLAN.md` §3.2.

- `parse_number`: fold `N<unit>` and the tight `N/D<unit>` primary; report
  `invalid duration unit after number` for `10m`/`10msx`/`1/8x`; backtrack so
  ordinary division still handles `1/2`.
- Parenthesized primary: apply an immediate postfix unit via `ApplyUnit`; report
  `invalid duration unit after ')'` for `(1+2)x`.
- `parse_multiplicative` `/`: consume an unparenthesized `N<unit>` via
  `DivDurLit` (after a right-side-literal lookahead that restores position on a
  miss), keeping `1/(4b)` and `1/-8b` on the ordinary `Div` path; reject
  `1/0b` at parse time.

## P3 — Evaluation, `divide`, and `parse_duration_seconds` — DONE

`PLAN.md` §3.3–§3.5.

- `eval_timed`: evaluate `ApplyUnit` (number → duration, duration → error) and
  `DivDurLit` (number → duration, duration → dimensionless number), with
  `division by zero` guards.
- `divide`: add `(Dur, Dur) -> Num`.
- Replace the whole-string `parse_duration_seconds` fallback with a direct
  `parse_timed_expr` + `eval_timed` delegation.
- `src/eval/command.rs`: extend the `step`/`dur` missing-unit diagnostics to
  `a 'b', 's', or 'ms' unit`; refresh the outdated module/enum/function doc
  comments in `src/params.rs`.

## P4 — `parse_duration_signal_expr` dimension tracking — DONE

`PLAN.md` §4.

- `src/signal_expr.rs`: thread a `ParsedExpr { expr, is_dur }` through the whole
  recursive-descent parser, replacing the local unit lexer with
  `scan_duration_unit`/`to_seconds`.
- Duration mode folds `N/D<unit>`, applies `(expr)<unit>`, and treats
  `left / N<unit>` as a scaling when `left` is not itself a duration and as a
  dimensionless ratio when it is.
- Enforce the explicit-unit rejections (`dur * dur`, `num / (dur)`, `(dur)<unit`,
  `1/2/4b`) while leaving unitless numbers/signals as seconds. Ordinary signal
  expressions (`duration_bpm: None`) are unchanged.

## P5 — Documentation updates — DONE

`PLAN.md` §5.

- `README.md`: replace the two-grammar split in Chapter 3 with the unified
  grammar and `dur / dur -> number`; update the Chapter 5 `lfo period` bullet,
  the Chapter 7 modulated-duration prose, and the Chapter 9 `@NAME:` `tail`
  note.

## P6 — Test coverage and acceptance — DONE

`PLAN.md` §6.

- `src/params.rs`: fraction literals, compound arithmetic, expression fractions,
  postfix units, slot recursion, dimensionless ratios, rest propagation, the
  error matrix, `parse_duration_curve`, and `parse_duration_seconds`.
- `src/signal_expr.rs`: a test-only constant evaluator with exact seconds for
  every fraction form, dynamic-signal shapes, slide targets, and the error
  matrix.
- `src/eval/tests.rs`: every duration site (`step`, `dur`, `env`, `slide`,
  `lfo period`, `bus tail`, `@name tail`, `delay time`), the constant-folding
  static-delay check, the modulated form, and the rejection matrix.
- `tests/cli.rs`: a WAV frame-count test for `step=(1+2)/4b` and a multi-site
  DSP render.
- Run `cargo fmt --check`, `cargo clippy --all-targets`, and the full
  `cargo test` suite.
