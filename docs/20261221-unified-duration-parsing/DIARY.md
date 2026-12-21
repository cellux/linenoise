# Diary

This file is an append-only progress log of completed work for this milestone.

## Rules

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Record *that* a design decision was resolved here, and record the decision
  itself in [`DECISIONS.md`](./DECISIONS.md).
- Track pending work in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the next session can pick up where the
  previous one left off.

## 2026-12-21T08:30:00Z — unified duration parsing implemented

Completed all phases in [`PHASES.md`](./PHASES.md); design rationale is in
[`DECISIONS.md`](./DECISIONS.md).

- `src/params.rs`: added `scan_duration_unit` and promoted `to_seconds` to
  `pub(crate)` (D1). `TimedExpr` gained `ApplyUnit` and `DivDurLit`, with
  `collect_slots` recursion (D2). `parse_number` folds `N<unit>` and the tight
  `N/D<unit>` primary and reports `invalid duration unit after number`;
  parenthesized primaries take an immediate postfix unit or report
  `invalid duration unit after ')'`; `parse_multiplicative` consumes
  `left / N<unit>` as `DivDurLit` and rejects `1/0b` at parse time. `eval_timed`
  and `divide` implement the new rules, including `dur / dur -> number`, and
  `parse_duration_seconds` is now a direct `parse_timed_expr` + `eval_timed`
  delegation (D3).
- `src/signal_expr.rs`: replaced the local duration lexer with the shared
  helpers and threaded `ParsedExpr { expr, is_dur }` through the parser, with the
  explicit-unit checks in duration mode and unchanged ordinary signal
  expressions (D4). `(expr)/N<unit>` emits `Mul(Div(expr, N), unit_seconds)` so
  `const_mod_value` still folds it (D5).
- `src/eval/command.rs`: `step`/`dur` missing-unit messages now read
  `a 'b', 's', or 'ms' unit`.
- `README.md`: Chapter 3 now documents one unified grammar and
  `dur / dur -> number`; Chapters 5, 7, and 9 updated to match.
- Tests: added params fraction/arithmetic/ratio/error/curve/seconds coverage,
  signal-expr exact-value, dynamic, slide-target, and error coverage, evaluator
  coverage for every duration site plus the constant-folding static-delay check
  and the rejection matrix, and CLI WAV coverage for `step=(1+2)/4b` and a
  multi-site DSP render.

Verification (from the repository root):

- `cargo fmt --check` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 439 unit tests and 42 CLI tests pass.

## 2026-12-21T08:37:00Z — review follow-up fixes

- `src/params.rs`, `src/signal_expr.rs`: added `self.skip_ws()` after `/` before
  `try_parse_bare_dur_literal()` so direct parser calls handle spaced
  expressions (`(1+2) / 4b`, `1 / 8b`, `1 / 2 / 4b`) consistently with the rest
  of the expression parsers, with unit tests in both modules.
- `src/signal_expr.rs`: replaced `is_some()` + `unwrap()` on `self.duration_bpm`
  with `if let Some(bpm) = self.duration_bpm`, clearing the
  `clippy::unnecessary_unwrap` warning.
- `README.md`: polished Chapter 3 (`...` instead of `…`, `expr/N<unit>` label
  matching unparenthesized examples, removed redundant whitespace remark).

## HANDOFF

No pending work. Phases P1–P6 and review follow-ups are complete.
