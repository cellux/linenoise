# Diary

This file is an append-only log of completed work.

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the implementing agent can pick up
  where it left off.

## 2026-12-20T16:20:08Z — P1–P3 implemented (language groundwork)

Completed `PHASES.md` P1, P2, and P3; P4–P9 remain.

- `src/util.rs`: dotted `is_identifier` (`segment ('.' segment)*`), shared
  `scan_identifier`, and deterministic `splitmix64` / `hash_unit_bipolar` /
  `hash_unit` helpers (D1).
- Rolled `scan_identifier` into `src/expr.rs`, `src/params.rs`
  (`TimedParser`), `src/signal_expr.rs`, and `src/eval.rs` (`expand`), so
  `$pitch-12` stays `($pitch) - 12`.
- `src/eval.rs`: braced `${name}` / `${name=default}` expansion with balanced
  braces, nested defaults, lazy default evaluation, and cycle detection (D2).
- `src/params.rs`: `Unit::Milliseconds` (`ms`), `SeqKind::Numeric`,
  `parse_hz` (D3).
- `src/signal.rs`: `LfoShape` / `LfoSync` / `LfoRecipe` with all six stateless
  shapes; `src/score.rs` accepts `lfo` as a signal constructor; `src/eval.rs`
  resolves and evaluates `~lfo` in `pitch`/`transpose`/`amp`, plumbed with a
  score-elapsed time for `sync=free` (D4).
- Added tests for dotted identifiers across every parser, braced defaults,
  `ms`, `parse_hz`, all LFO shapes, argument validation, and free-LFO
  continuity.

Verified: `cargo test` green (208 unit + 31 integration),
`cargo clippy --all-targets` clean, `cargo fmt` applied.

## 2026-12-20T16:37:17Z — P4–P9 implemented (milestone complete)

Completed the remaining phases. The tree is green and the milestone's
acceptance criteria are covered.

- **P4 — blocks and stack IR.** `src/score.rs` parses bare `NAME:` headers with
  blank/comment skipping, `NAME=VALUE` local assignment lines, word-invocation
  lines, reserved-word collisions, and lazy `unknown command` resolution for any
  identifier. `src/eval.rs` adds `BlockCompiler`, positional `DspNode`
  programs, total stack checking, sub-block inlining with recursion/bus
  detection, and `$pitch`/`$amp` sentinels (D5, D6).
- **P5 — DSP primitives.** New `src/dsp/{mod,osc,filter,fx}.rs` with PolyBLEP/
  PolyBLAMP `osc` (split detune, thru-zero FM, hard sync, synced noise,
  4-tuple PRNG), ZDF TPT-SVF `filter` variants with saturation and key
  tracking, and the stack/utility words.
- **P6 — bus, unison, lifetime.** One `bus` per block, pre/post stack
  discipline, command bus summing, unison with stereo spread and the unity
  balance law (D8).
- **P7 — effects and tails.** `distort`, `crush`, `phaser`, `ringmod`,
  `compress`, `eq`, `pan`, `delay`, and `chorus`, plus the silence-window tail
  terminator and trimming (D9).
- **P8 — true stereo.** Interleaved `Render.samples`, `wav` written directly,
  `playback` frame accounting fixed, and `ch=2` no longer duplicates mono
  (D10, D11).
- **P9 — example and docs.** `examples/synth1.ln` builds a full Synth1-style
  instrument (dual osc + sub/FM/sync, filter with key tracking, LFO vibrato and
  tremolo, unison spread, and distortion/EQ/pan/delay/chorus); `README.md`
  documents dotted identifiers, `${name=default}`, `ms`, `lfo`, blocks, `bus`,
  true stereo, and every DSP word; new unit and CLI tests cover the acceptance
  criteria.

Verified: `cargo test` green (243 unit + 32 integration),
`cargo clippy --all-targets` clean, `cargo fmt` applied.

## HANDOFF

No pending work. The milestone's phases P1–P9 are all `DONE`.

## 2026-12-20T16:45:00Z — final verification pass

Applied two follow-ups found while reviewing the acceptance criteria: unison
`phase` now offsets every oscillator's initial phase, and block voice lifetime
now follows pre-bus `gain level` envelopes in addition to the command `amp`
(D12). Added tests for both. Final state: `cargo test` green
(245 unit + 32 integration), `cargo clippy --all-targets` clean, `cargo fmt
--check` clean, and `examples/synth1.ln` renders in both `ch=1` and `ch=2`.

## 2026-12-20T16:52:00Z — code review fixes

Addressed all findings from the post-implementation review:

- `src/score.rs`: allow built-in DSP words to accept their own parameter names
  such as `crush bits=8` while still rejecting timing builtins on block-local
  assignments and sub-block calls.
- `src/eval.rs`: allow post-`bus` `filter` without `track=` and include
  `transpose` in `NodeCtx::voice_pitch`; use `command.recipe.sample_rate` in
  `commit_pattern` for `quiet_samples` and `tail_samples`; expand `osc phase=`
  before checking `"free"`; compute block voice lifetime only from pre-`bus`
  `gain` envelopes (following `$amp`, D13); reject non-finite `Mod` values in
  `NodeCtx::eval_mod`; report `BlockLine::Assign`'s own line number; fix
  off-by-one `block_contains_bus` check; replace `Box::new(Compress::new())`
  with `Box::default()`.
- `src/dsp/osc.rs`: fix inverted PolyBLAMP sign on `OscWave::Tri`, clamp `pw`
  per sub-oscillator across `0 < dt < 0.5`, and wrap `phase_hi`/`phase_lo` and
  `master` into `[0, 1)`.
- `src/dsp/fx.rs`: blend `DistortType::Asym` DC blocker smoothly from `drive=0`
  for continuity, and scale `DelayType::PingPong` L→R transfer by `feedback`.
- `examples/synth1.ln`: add sub-oscillator, ring mod (`mul`), filter ADSR, mod
  envelope, concurrent multi-voice patterns, realistic semitone detunes, and
  fix `eq.tone`.
- Added regression tests across `score.rs`, `osc.rs`, `fx.rs`, and `eval.rs`.
