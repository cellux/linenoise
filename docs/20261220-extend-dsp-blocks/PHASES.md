# Phases

This file turns `PLAN.md` (the milestone specification) into an ordered set of
implementable, independently testable phases.

Progress is recorded separately in the append-only `DIARY.md`, and design
decisions that stay in force across phases live in `DECISIONS.md`.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Language, compiler, and DSP foundations — DONE

`PLAN.md` §2.

- `src/signal_expr.rs`: `parse_duration_signal_expr` sharing `Parser` via a
  `duration_bpm` field; `ms`/`s`/`b` unit folding and the backtracking
  `N/D<unit>` shorthand; duration-aware slide targets.
- `src/dsp/mod.rs`: `CompileCtx::{expand_raw, mod_duration, const_mod_value}`;
  `mod_duration_or_default`; `EnvEffect::SplitOne`; `db_to_lin`/`lin_to_db`;
  `DelayLine::read_cubic` with a linear fallback near the write head.
- `src/eval/compile.rs`: the new `CompileCtx` methods, signal registration
  refactor, constant folding, and `SplitOne` env-stack propagation.
- `src/score.rs`: the 17 new reserved DSP words, plus a test asserting every
  `dsp::BLOCKS` name is reserved.

## P2 — Timbral shaping — DONE

`PLAN.md` §3.

- New modules `fold`, `comb`, `allpass`, `formant`, `dcblock`.
- Extensions: `filter` (`notch`, `hp24`, `bp24`, `ap12`), `osc`
  (`pink`, `brown`), `eq` (`type=peak|lowshelf|highshelf`).

## P3 — Space — DONE

`PLAN.md` §4.

- New modules `reverb` (8-line modulated Hadamard FDN + input diffusion) and
  `diffuse` (four-stage stereo all-pass).
- `delay` extension: modulatable `time` with a static linear-read fast path and
  a cubic-read modulated path, plus an optional `max` ceiling.

## P4 — Dynamics — DONE

`PLAN.md` §5.

- New modules `limit` (lookahead brickwall), `gate`, `transient`, `clip`.
- `compress` extensions: `knee`, `mix`, and the high-passed `sc.hpf` detector.

## P5 — Stereo manipulation — DONE

`PLAN.md` §6.

- New modules `width` (mid/side + bass mono) and `haas` (micro-delay widener).
- `lr.split`/`lr.merge` and `ms.split`/`ms.merge` with `SplitOne`/`MergeTwo`
  envelope effects.

## P6 — Documentation, examples, and end-to-end tests — DONE

`PLAN.md` §8–9.

- `README.md` DSP table, modulated-duration and stereo-workflow sections.
- `examples/westcoast.ln`, `examples/space.ln`, `examples/dynamics.ln`.
- Unit tests in every new module and every extension; evaluator integration
  tests in `src/eval/tests.rs`; CLI WAV tests in `tests/cli.rs` (including a
  sweep over every `examples/*.ln`).
- Verified bit-for-bit identical WAV output for all pre-existing examples.
