# Diary

Append-only log of completed implementation work for [PLAN.md](PLAN.md).

## Rules

- Every entry must include an ISO-8601 timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the next session can pick up cleanly.

## 2026-12-21T10:50:00Z — eight composer-ergonomics features implemented

Completed phases P1–P9 in [`PHASES.md`](./PHASES.md); design rationale is in
[`DECISIONS.md`](./DECISIONS.md).

- `src/signal.rs`: `Curve::In`/`Curve::S` (P1); `LfoSync::Pattern` and
  `RampRecipe` (P8).
- `src/scale.rs`: eight named modes and their aliases (P2).
- `src/chord.rs` (new): named chord-quality table and parser (P6).
- `src/params.rs`: barline/`||` scanning, whitespace, sustain flags,
  `SlotValue { Scalar, Dur, Chord }`, the `[ ... ]` array parser, and the
  `Option<TimedValue>` `eval_timed` resolver (P3–P6).
- `src/signal_expr.rs`: `allow_chords` mode and chord atoms (P6).
- `src/score.rs`: `PatternBlock`/`PatternCall`/`Repeat`, `%name:` and
  `repeat N` parsing, `ramp` constructor, and the inline `osc freq=` conflict
  check (P7, P8).
- `src/eval/evaluator.rs`: auto-tie/array/DSP-duration wiring (P4, P5),
  pattern-block expansion with inherited scopes and cycle guard, the `repeat`
  rebuild loop (P7), `ramp` resolution (P8).
- `src/eval/command.rs`: per-lane chord voice expansion, tie-arity/single-source
  validation, lane-aware tracks (P6).
- `src/eval/signal.rs`, `src/eval/program.rs`: `ResolvedSignal::Chord`/`Ramp`,
  `SignalTrack::Ramp`, and `pattern_seconds` threaded through `SignalTrack::eval`
  (P6, P8).
- `src/dsp/osc.rs`: `freq=`/`sync.freq=` (P8).
- `src/dsp/reverb.rs`: `type=fdn|dattorro`, `level=`, FDN unity calibration, and
  a Dattorro figure-eight implementation with per-half-loop RT60 (P8).
- `README.md`: all eight features documented in book prose (P9).

Verification (from the repository root):

- `cargo fmt --check` — clean.
- `cargo clippy --all-targets -- -D warnings` — no warnings.
- `cargo test` — 521 unit tests and 42 CLI tests pass.
- All reverb-using examples render via `lnc` with peaks below full scale (max
  0.977 on `goa_trance.ln`).

## 2026-12-21T11:40:00Z — chord slide targets completed

Closed the one item left outstanding in the previous entry.

- `src/expr.rs`: added `Expr::Chord`, `chord_len`, and the chord-aware
  `eval_voices`/`voices_combine` (elementwise with scalar broadcast; mismatched
  arities error). Scalar `eval` rejects a chord outright.
- `src/signal_expr.rs`: `parse_slide_target` now tries a chord atom when
  `allow_chords` is set, and `to_scalar_expr` maps `RawSignalExpr::Chord` to
  `Expr::Chord` instead of erroring.
- `src/eval/command.rs`: `literal_chord_len` descends into slide targets (so
  priority/arity/source checks see them), and the slide arm evaluates the target
  per lane, keeping component `lane` (a one-element target broadcasts).
- `src/eval/signal.rs`: slide-target validation uses `eval_voices`.

Tests: `signal_expr` chord-slide parsing, `expr` voice broadcasting, and
`eval` literal-vs-slot equality, gliding, and source-conflict cases. Verification:
`cargo fmt --check` clean, `cargo clippy --all-targets -- -D warnings` clean,
`cargo test` 527 unit + 43 CLI passing.

## HANDOFF

- **No pending feature work.** All eight `PLAN.md` features, including chord
  slide targets, are implemented and tested.
- **Example makeup gains.** The FDN wet output is unity-calibrated
  (`FDN_WET_SCALE = 2.48`, `DATTORRO_WET_SCALE = 2.49`) versus the previous
  ~0.4x wet gain. All current examples stay below full scale, but future reverb
  additions should keep this calibration in mind.
