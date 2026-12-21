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

## 2026-12-21T09:04:41Z — milestone implemented

Completed all phases in `PHASES.md`:

- `src/scale.rs`: added `degree_f64_to_midi` with piecewise-linear semitone
  interpolation, exact integer short-circuit, and `MAX_EXACT_INT` /
  non-finite rejection (D2).
- `src/builtin.rs`: `degree` is `ValueType::Number` and modulatable; tests
  updated.
- `src/params.rs`: removed `StepExpr` / `parse_step_expr`; `parse_tie_expr`
  returns `Result<Expr>` (D5).
- `src/eval/evaluator.rs`: `degree` parsed via `parse_signal_param` with note
  literals rejected (D1); `tie` an `Expr`; `scale_offsets` an `Arc<[u32]>`.
- `src/eval/signal.rs`: added `SignalTrack::Degree` and its per-sample mapping;
  exposed `is_pure` / `eval_scalar` to the recipe layer.
- `src/eval/command.rs`: `degree: Option<SignalParam>`, eager scalar
  validation, and MIDI folding of pure degree expressions with dynamic tracks
  wrapped in `SignalTrack::Degree` (D3).
- Voice lifetime is unchanged: degree envelopes/LFOs do not extend it (D4).
- Added unit tests in `src/scale.rs`, `src/builtin.rs`, `src/params.rs`, and
  `src/eval/tests.rs`, plus a CLI WAV test in `tests/cli.rs`.
- Updated `README.md` Chapters 3–5 and the `src/signal_expr.rs` /
  `src/eval/tests.rs` comments.

Verified: `cargo test` green (460 unit + 43 integration),
`cargo clippy --all-targets -- -D warnings` clean, `cargo fmt --check` clean.

## HANDOFF

No pending work.
