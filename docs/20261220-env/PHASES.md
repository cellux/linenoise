# Phases

This file turns `PLAN.md` (the milestone specification) into an ordered set of
implementable, independently testable phases.

Progress is recorded separately in the append-only `DIARY.md`, and design
decisions that stay in force across phases live in `DECISIONS.md`.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — `env` constructor and signal resolution — DONE

`PLAN.md` §2.1 and §4.1.

- `src/score.rs`: add `"env"` to `SIGNAL_CONSTRUCTORS`; empty bodies and unknown
  constructors remain parse errors.
- `src/eval.rs`: route `"env" | "adsr"` through `resolve_named_signal` and
  `resolve_slide`; keep the envelope/slide mix-up diagnostic and the post-bus
  restriction (both reach `ResolvedSignal::Env`).

## P2 — Envelope representation and evaluation — DONE

`PLAN.md` §3.

- `src/signal.rs`: add `EnvelopeMode { Gated { sustain, release,
  release_curve }, OneShot }` and extend `EnvelopeRecipe` with `hold` and
  `mode`.
- Rewrite `value`/`before_release` around the shared `attack -> hold -> decay`
  prefix with a mode-provided `target`; add `duration(gate)`.
- Guarantee zero-length segments and negative time never divide by zero or
  return `NaN`.

## P3 — Parameter parsing and combination validation — DONE

`PLAN.md` §2.2–2.3 and §4.1.

- `src/eval.rs`: `parse_env` with `expected NAME=VALUE`, unknown, and duplicate
  diagnostics; `hold` rejects any curve modifier; `sustain` must be finite.
- Factor a shared `const_duration_value` for `attack`/`hold`/`decay`/`release`
  and update the missing-unit message to `a signal duration must have a 'b',
  's', or 'ms' unit`.
- Enforce the 14 valid / 18 invalid subset matrix in the plan's priority order,
  reporting every error at the declaration line.

## P4 — Voice lifetime and pattern tails — DONE

`PLAN.md` §4.2.

- `src/eval.rs`: replace `max_release` / `max_release_with_amp` with
  `max_env_duration` / `max_env_duration_with_amp` on `ResolvedSignal`, and
  `SignalParam::max_env_duration`.
- `build_voice`: `end = max(gate, first_onset + max_env_duration)`; the built-in
  `: sine` follows `amp`, blocks follow pre-bus `gain level` (following `$amp`),
  and an unused command `amp=~env` does not extend a block voice.
- One-shot tails grow the pattern's rendered length without changing its logical
  duration; non-amp envelopes still do not extend the voice.

## P5 — Documentation and examples — DONE

`PLAN.md` §5.

- `README.md`: introduce `env` (with `adsr` as its alias), document the five
  parameters, the three families, early gate-off, and the voice-lifetime rule;
  update the remaining `adsr`-specific prose.
- `examples/modulation.ln`: use `env`; keep `examples/synth1.ln` unchanged so it
  stays an end-to-end `adsr`-alias regression.

## P6 — Test coverage and acceptance — DONE

`PLAN.md` §6.

- Update the three `signal.rs` struct-literal tests and the legacy `adsr`
  missing-release test; add envelope-math (one-shot, gated, early gate-off,
  zero-length, curves, `duration`), the full combination matrix, parser,
  parameter-error, misuse, `$var`, rendering, block, tie, and CLI WAV coverage.
- Run `cargo fmt`, `cargo clippy --all-targets`, and the full `cargo test`
  suite.
