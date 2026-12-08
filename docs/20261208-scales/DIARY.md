# Diary

This file is an append-only log of completed implementation work. Every entry includes a timestamp, and earlier entries are never edited. Pending work is tracked in a single `HANDOFF` section at the end of the file, which is updated before each context flush.

## 2026-12-08 21:20 UTC — Scales and scale-degree pitch selection implemented

Implemented the plan in `PLAN.md`, completing Phases 1-8 in `PHASES.md`.

- **Scale module** (`src/scale.rs`): added a validated `Scale` type holding strictly increasing one-octave offsets, all ten canonical named scales with their case-sensitive aliases, compact custom-scale parsing, interval-rotation mode derivation (`Scale::mode_offsets`), and `degree_to_midi` with Euclidean octave wrapping. Named and custom mismatches are diagnosed distinctly.
- **Root and degree parsing** (`src/params.rs`): extracted the absolute base parser shared by `parse_pitch` and the new `parse_root`; added `SeqKind::Degree`/`SeqKind::Transpose` pitch-like sequence kinds and a `StepExpr` type (`Rest` or expression) with `parse_step_expr` for `degree` and `transpose`.
- **Evaluator** (`src/eval.rs`): added default/current `scale`, `root`, and `mode` state (major, C4, 0) and their settings cases; extended command parsing with `degree` and `transpose`, rejected duplicates and `pitch`+`degree`, resolved slot references per kind, and derived the effective scale once per command. Per-step pitch selection is explicit `pitch`, then `degree`, then implicit `A4`; transpose is added, rests propagate, non-finite MIDI values are rejected, and the result is clamped to `0..127` before `midi_to_freq`. Existing rest/phase and duration behavior is unchanged.
- **Shared helper** (`src/util.rs`): added `exact_int` and `MAX_EXACT_INT` for the `2^53-1` exactly representable integer range, used by both `mode` and `degree` validation.
- **Docs**: README documents the three settings, the scale/alias table, custom-scale constraints, mode rotation examples, degree and transpose rules, mutual exclusion, and final clamping. `DECISIONS.md` records D23-D32; `PHASES.md` records the eight phases.
- **Examples**: added `examples/scales.ln` covering a major degree sequence, a named natural-minor scale, a custom pentatonic scale with a root change and Dorian mode, and an explicit pitch with fractional transpose.
- **Tests**: 87 unit tests (scale parsing/aliases/modes/wrapping, root parsing, step expressions, and evaluator coverage including degree-vs-pitch waveform equality, mode selectivity, later-only settings, rest propagation, clamping, fractional transpose, and sequence length) plus 13 end-to-end CLI tests including a scale-score render. Existing tests are unchanged.
- **Verification**: `cargo fmt --check` clean, `cargo clippy --all-targets` clean, `cargo test` green (100 tests). Manual smoke test: `ln examples/scales.ln -o /tmp/scales.wav` wrote a 307244-byte WAV and exited 0.

## HANDOFF

No pending work. All plan completion criteria are implemented and covered by hardware-independent tests.
