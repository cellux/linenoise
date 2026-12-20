# Diary

This file is an append-only log of completed work.

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the implementing agent can pick up
  where it left off.

## 2026-12-20T18:05:00Z — generic `env` signal constructor

Completed all phases in `PHASES.md`; design rationale is in `DECISIONS.md`.

- `src/signal.rs`: `EnvelopeRecipe` gained `hold` and an `EnvelopeMode`
  (`Gated { sustain, release, release_curve }` or `OneShot`). `value` /
  `before_release` now share the `attack -> hold -> decay` prefix with a
  mode-provided `target`; `duration(gate)` reports `gate + release` (gated) or
  `attack + hold + decay` (one-shot). Negative time returns `0.0` and every
  segment guard is `> 0.0`, so zero-length segments stay finite (D2, D5).
- `src/eval.rs`: `parse_adsr` became `parse_env`, accepting the five parameters
  in any order, selecting one of three families, and enforcing the 14 valid / 18
  invalid subset matrix in the plan's priority order (D3). `hold` rejects a
  curve suffix while `attack`/`decay`/`release` accept one, all sharing a new
  `const_duration_value` evaluator whose missing-unit message now includes `ms`
  (D4). `"env" | "adsr"` resolve to `ResolvedSignal::Env` and remain rejected
  after `bus` and with slide syntax (D1). `max_release` /
  `max_release_with_amp` were replaced by `max_env_duration` /
  `max_env_duration_with_amp`, and `build_voice` now sets
  `end = max(gate, first_onset + max_env_duration)`, so one-shot tails extend
  the rendered length while the logical duration is unchanged; blocks follow
  pre-bus `gain level` only (D6).
- `src/score.rs`: `"env"` added to `SIGNAL_CONSTRUCTORS`.
- `README.md`: the time-varying-signals section introduces `env` and its `adsr`
  alias, the five parameters, the three families, early gate-off, and the
  generalized voice-lifetime rule; remaining `adsr` prose updated.
- `examples/modulation.ln`: switched to `env`; `examples/synth1.ln` left
  unchanged as the `adsr`-alias regression.
- Tests: updated the three `signal.rs` envelope tests and the legacy
  `adsr`-missing-release test; added coverage for all one-shot/gated shapes,
  curves, early gate-off, zero-length and negative time, `duration`, the full
  14/18 combination matrix, parameter errors, `$var` expansion, envelope/slide
  and post-bus misuse, one-shot tail growth, block gain lifetime, tied-note
  non-retrigger, and a CLI `env`-shapes WAV render.

Verification (from the repository root):

- `cargo fmt --check` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 274 unit tests and 33 CLI tests pass, including the new
  envelope, combination-matrix, voice-lifetime, example-render, and WAV
  coverage.

## HANDOFF

No pending work. Phases P1–P6 are all `DONE`.
