# Phases

This file turns `PLAN.md` (the milestone specification) into an ordered set of
implementable, independently testable phases.

Progress is recorded separately in the append-only `DIARY.md`, and design
decisions that stay in force across phases live in `DECISIONS.md`.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Dotted identifiers, `ms`, and shared scanning — DONE

Language groundwork from `PLAN.md` §2.1 and §2.3.

- `src/util.rs`: dotted `is_identifier` (`segment ('.' segment)*`, rejecting
  leading/trailing/doubled dots), shared `scan_identifier`, and deterministic
  `splitmix64` / `hash_unit_bipolar` helpers.
- Roll `scan_identifier` into every incremental identifier scanner
  (`src/expr.rs`, `src/params.rs` `TimedParser`, `src/signal_expr.rs`,
  `src/eval.rs` `expand`).
- `src/params.rs`: `Unit::Milliseconds` (`ms`), `SeqKind::Numeric`, `parse_hz`.
- `-` stays the subtraction operator, so `$pitch-12` is `($pitch) - 12`.

## P2 — Braced variable expansion and defaults — DONE

`PLAN.md` §2.2: `${name}` and `${name=default}` in `src/eval.rs` `expand`, with
balanced-brace scanning, lazy default evaluation, nested defaults, and cycle
detection.

## P3 — `lfo` time-varying signal — DONE

`PLAN.md` §2.4: `LfoShape`, `LfoSync`, `LfoRecipe` in `src/signal.rs`; `"lfo"`
in `SIGNAL_CONSTRUCTORS`; `SignalTrack::Lfo` evaluation in `src/eval.rs`
(`sync=key` / `sync=free`, score-time reset at `/`).

## P4 — Block definitions and DSP stack IR — DONE

`PLAN.md` §3.1–3.3 and §6: `Statement::Block` in `src/score.rs` (blank-line
delimitation, `NAME=` local assignments, word invocation lines, reserved word
collision), any valid command identifier at parse time, and `src/dsp/mod.rs`
with `DspOp`, `CompiledBlock`, total static stack checking, block-call inlining
with cycle detection, and `$pitch`/`$amp` synthetic bindings.

## P5 — Synth DSP primitives — DONE

`PLAN.md` §4: stack/utility words (`dup`, `drop`, `swap`, `over`, `rot`, `add`,
`sub`, `mul`, `mix`, `gain`), `osc` (PolyBLEP/PolyBLAMP, PWM, continuous
detune, thru-zero FM, hard sync, synced noise, 4-tuple PRNG), and `filter`
(ZDF TPT-SVF `lp12`/`lp24`/`hp12`/`bp12`, resonance, saturation, key tracking).

## P6 — Bus split, unison, and voice lifetime — DONE

`PLAN.md` §3.3–3.4 and §4.4: one `bus` per block, pre/post-bus stack
discipline, voice summing, unison with stereo spread and unity pan law, and
voice end = gate + max release over pre-bus `gain` ADSRs.

## P7 — Post-voice stereo effects and tails — DONE

`PLAN.md` §4.5: `distort`, `crush`, `phaser`, `ringmod`, `compress`, `eq`,
`pan`, `delay`, `chorus`, and the silence-window tail terminator.

## P8 — True stereo rendering and output — DONE

`PLAN.md` §5: interleaved `Render.samples`, stereo score buffer, `ch=1`/`ch=2`
conversion, finite/range validation, `WAV` and playback updates.

## P9 — End-to-end example, docs, and acceptance tests — DONE

`examples/synth1.ln`, `README.md`, and the acceptance tests from `PLAN.md` §8.
