# Phases

This file turns [`PLAN.md`](./PLAN.md) (the milestone specification) into an
ordered set of implementable, independently testable phases.

Progress is recorded separately in the append-only [`DIARY.md`](./DIARY.md);
design decisions that stay in force across phases live in
[`DECISIONS.md`](./DECISIONS.md).

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Interpolation curves `:in` and `:s` — DONE

`PLAN.md` §5.

- `src/signal.rs`: add `Curve::In` and `Curve::S` to `Curve::parse`/`Curve::eval`
  (`In(t) == 1 - Exp(1 - t)`, `S(t) == 0.5 * (1 - cos(pi t))`), with endpoint,
  monotonicity, symmetry, and mirror tests. Usable everywhere a curve is
  accepted (`env`/`adsr`/`slide`/`ramp`).

## P2 — Built-in musical modes in `scale=` — DONE

`PLAN.md` §6.

- `src/scale.rs`: add `ionian`, `dorian`/`dor`, `phrygian`/`phr`, `lydian`/`lyd`,
  `mixolydian`/`mix`, `aeolian`, `locrian`/`loc`, and `phrygian-dominant`/`pd` to
  `named_offsets`, plus a test asserting each equals the corresponding
  `major`-scale rotation.

## P3 — Slot barlines, whitespace, and `||` hold — DONE

`PLAN.md` §1.

- `src/params.rs`: rewrite `parse_slot_seq` to trim whitespace, scan raw `|`
  runs *before* whitespace stripping, reject runs of three or more and any
  interior `||`, treat a trailing `||` as non-cycling, and ignore single `|`
  barlines and spaces everywhere.
- Migrate the breaking change (`|` -> `||`) in `examples/variables.ln` and
  `README.md`, and update unit/CLI tests.

## P4 — Inline slot sustain `-` (auto-tie) — DONE

`PLAN.md` §2.

- `src/params.rs`: `SlotSeq` stores per-step `sustains: bool` and exposes
  `is_sustain`; `-` repeats the previous value (error at step 0 or after a
  rest).
- `src/eval/command.rs`: `NoteValues` carries `explicit_tie` and `auto_tie`, and
  `build_voices` applies the rest-precedence and preceding-rest-safety rules.
  Sustains in `amp`/`dur`/`step`/`tie`/DSP slots repeat values without tying.

## P5 — Array / multi-token slots `[ ... ]` — DONE

`PLAN.md` §3.

- `src/params.rs`: add `SlotValue { Scalar, Dur, Chord }`, an array-slot parser
  with per-`SeqKind` token grammar, `[ ... ]` framing/`||` edge cases, and typed
  duration tokens; `eval_timed`'s resolver now returns `Option<TimedValue>`.
- `src/eval/evaluator.rs`/`command.rs`/`compile.rs`: `tie=` uses
  `SeqKind::Numeric`; DSP duration mods register as `SeqKind::Duration` and
  resolve through a `dsp_duration_slots` map converted to seconds at `bpm`.

## P6 — Polyphonic chords — DONE

`PLAN.md` §4.

- `src/chord.rs` (new): 28 named chord qualities and `try_parse_named_chord`.
- `src/params.rs`/`src/signal_expr.rs`: `allow_chords` mode, comma chords
  (tighter than arithmetic), `Note:quality` named chords, `SlotValue::Chord`,
  and `RawSignalExpr::Chord`.
- `src/eval/command.rs`: lane expansion in `build_voices`, single-chord-source
  validation, tie-arity validation, mixed-arity untied steps, tied rests on
  chords, and lane-aware `build_track`. DSP parameters keep `allow_chords =
  false`, so chords are rejected in monophonic contexts.
- `Expr::Chord` and `expr::eval_voices` let a slide target be a chord
  (`~slide<C3,E3,G3`, `~slide<&chords`), gliding every voice; `build_track`
  reads the target once per lane.

## P6b — Chord slide targets — DONE

`PLAN.md` §4 (slide/broadcast rules).

- `src/expr.rs`: `Expr::Chord`, `expr::chord_len`, `expr::eval_voices`, and a
  broadcasting `voices_combine` (mismatched arities error).
- `src/signal_expr.rs`: `parse_slide_target` tries a chord atom in chord mode;
  `to_scalar_expr` maps a chord target to `Expr::Chord`.
- `src/eval/command.rs`/`src/eval/signal.rs`: lane component selection and
  chord-aware scalar validation for slide targets.

## P7 — Pattern repetition and reusable pattern blocks — DONE

`PLAN.md` §7.

- `src/score.rs`: `PatternBlock`/`PatternStep`/`PatternCall`, the `repeat N`
  directive (token-delimited so `repeat=4` stays a setting), and `parse_pattern_block`
  (no leading-blank skip).
- `src/eval/evaluator.rs`: `pattern_blocks` storage, recursive expansion with a
  cycle guard, inherited `LocalFrame` overrides threaded through
  `prepare_command`, override-key validation, and a `repeat` rebuild loop in
  `commit_pattern`.

## P8 — DSP and signal ergonomics — DONE

`PLAN.md` §8.

- `src/dsp/osc.rs`: `freq=`/`sync.freq=` (unitless Hz, mutually exclusive with
  `pitch`/`sync.pitch`, usable post-bus); `src/score.rs` rejects the inline
  hoisting conflict.
- `src/signal.rs`/`src/eval/signal.rs`/`src/eval/program.rs`: `LfoSync::Pattern`
  with `pattern_seconds` threaded through `SignalTrack::eval`, and the `ramp`
  signal constructor (`RampRecipe`, `ResolvedSignal::Ramp`,
  `SignalTrack::Ramp`, `resolve_slide` guard).
- `src/dsp/reverb.rs`: `type=fdn|dattorro`, unity wet calibration for both
  topologies, `level=`, a Dattorro figure-eight tank with per-half-loop RT60 and
  `sr=8` clamping, and per-topology tail windows. Existing reverb tests and
  examples audited (one CLI test input amp trimmed).

## P9 — Documentation and example audit — DONE

`PLAN.md` acceptance criteria §2–§3.

- `README.md` updated in its book prose style for all eight features.
- Every shipped `examples/*.ln` renders cleanly via `lnc` with no out-of-range
  samples; every reverb-using example's peak stays below full scale.
