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

## 2026-12-20T20:45:10Z — Milestone implemented (P1–P6 complete)

Completed all phases in `PHASES.md`. The tree is green and the acceptance
criteria in `PLAN.md` §9 are covered.

- `src/signal_expr.rs`: `parse_duration_signal_expr` with a `duration_bpm`
  parser field; `ms`/`s`/`b` unit folding and the backtracking `N/D<unit>`
  shorthand; duration literals inside slide targets (D1).
- `src/dsp/mod.rs`: `CompileCtx::{expand_raw, mod_duration, const_mod_value}`;
  `mod_duration_or_default`; `EnvEffect::SplitOne`; `db_to_lin`/`lin_to_db`;
  `DelayLine::read_cubic` with the linear near-write-head fallback; and the 17
  new `BLOCKS` registrations (D2, D3).
- `src/eval/compile.rs`: the new `CompileCtx` methods, `register_signal`
  refactor, constant folding, and `SplitOne` env-stack propagation.
- `src/score.rs`: 17 new `RESERVED_WORDS`, verified against `dsp::BLOCKS` by a
  unit test.
- New modules: `fold`, `comb`, `allpass`, `formant`, `dcblock`, `reverb`,
  `diffuse`, `limit`, `gate`, `transient`, `clip`, `width`, `haas`, `lr`, `ms`.
- Extensions: `filter` (`notch`/`hp24`/`bp24`/`ap12`), `osc` (`pink`/`brown`),
  `eq` (`lowshelf`/`highshelf`), `delay` (modulatable `time` + `max`),
  `compress` (`knee`/`mix`/`sc.hpf`).
- `README.md`: extended DSP-word table, modulated-duration section, and stereo
  split/merge workflow.
- New examples `examples/westcoast.ln`, `examples/space.ln`,
  `examples/dynamics.ln`.
- Tests: per-module unit tests, evaluator integration tests, and CLI WAV tests
  (including a sweep over every `examples/*.ln`).

Verified: `cargo test` green (385 unit + 39 integration), `cargo clippy
--all-targets -- -D warnings` clean, `cargo fmt --check` clean. All 13
pre-existing examples render bit-for-bit identical WAV output versus `HEAD`.
