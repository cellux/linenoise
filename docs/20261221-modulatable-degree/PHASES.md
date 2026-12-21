# Phases

This file turns [`PLAN.md`](./PLAN.md) (the milestone specification) into an
ordered set of implementable, independently testable phases.

## Rules

- Each phase should be small enough to implement and verify independently.
- Progress is recorded separately in the append-only [`DIARY.md`](./DIARY.md);
  design decisions that stay in force across phases live in
  [`DECISIONS.md`](./DECISIONS.md).
- Once a phase is finished, it does not change.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Real-valued degree mapping — DONE

- `src/scale.rs`: add `degree_f64_to_midi(effective, root, degree)` alongside
  `degree_to_midi`. It interpolates piecewise-linearly in semitones between
  `floor(degree)` and `floor(degree) + 1`, returning `None` for non-finite or
  out-of-`MAX_EXACT_INT` degrees, and short-circuits integer degrees to the
  exact integer mapping.
- Unit tests: exact integer agreement, positive/negative fractional
  interpolation across octave boundaries, one-note and chromatic scales, and
  out-of-range / non-finite rejection.

## P2 — Builtin registry and `StepExpr` cleanup — DONE

- `src/builtin.rs`: `degree` becomes `ValueType::Number` / `modulatable: true`;
  update the modulatable test and add a number-type assertion.
- `src/params.rs`: remove `StepExpr` and `parse_step_expr`; change
  `parse_tie_expr` to return `Result<Expr>`; port the unit test.

## P3 — Evaluator, recipe, and track integration — DONE

- `src/eval/signal.rs`: add `SignalTrack::Degree { inner, root, offsets }` and
  its `eval` arm mapping through `degree_f64_to_midi`; make
  `ResolvedSignal::is_pure` / `eval_scalar` `pub(crate)`.
- `src/eval/evaluator.rs`: parse `degree` via `parse_signal_param` (note
  literals stay rejected), parse `tie` as `Expr`, and store
  `scale_offsets: Arc<[u32]>`.
- `src/eval/command.rs`: `degree: Option<SignalParam>`, `tie: Expr`,
  `scale_offsets: Arc<[u32]>`; validate degree scalars eagerly in
  `materialize`; fold pure scalar/slot degrees directly to MIDI in
  `build_pitch_track` and wrap dynamic ones in `SignalTrack::Degree`.

## P4 — Test coverage — DONE

- `src/eval/tests.rs`: fractional scalar degrees, tied compound slot degrees,
  arriving/departing degree slides, slide fitting errors, envelope/LFO
  modulation and lifetime non-extension, composition with `transpose` and
  `filter track=`, rests and tied rests, natural command length, and error
  cases.
- `tests/cli.rs`: end-to-end WAV render of `degree=~glide<&melody+~vib*0.1`.

## P5 — Documentation — DONE

- `README.md` Chapters 3, 4, and 5 describe `degree` as a signal expression
  with piecewise-linear fractional mapping and mark it modulatable; add a
  `degree` modulation example and note that degree envelopes do not extend
  voice lifetime.
- `src/signal_expr.rs` and `src/eval/tests.rs` comments include `degree`.
