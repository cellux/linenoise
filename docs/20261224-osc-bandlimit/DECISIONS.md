# Decisions

This file records the design decisions that shape the implementation of the
milestone specified in `PLAN.md`.

It is deliberately separate from `PHASES.md` (ordered work) and `DIARY.md`
(append-only progress log):

- A **phase** is finished and then never changes.
- A **decision** stays in force and is referenced by several phases until it is
  explicitly superseded.
- `DIARY.md` records *that* a decision was resolved, not the decision itself.

## Rules

- Decisions are never deleted.
- When a decision changes, mark the old one `superseded by Dn` and add a new
  decision entry.

## D1 — Canonical shared periodic set

The shared periodic waveform vocabulary is `sine`, `tri`, `saw`, and `pulse`.
`LfoShape::Square` is replaced by `LfoShape::Pulse`; `square` remains an accepted
alias everywhere (`osc wave`, `lfo shape`, and the DSP `lfo` block word). The
ideal `sine`/`tri`/`saw`/`pulse` evaluators live in `src/signal.rs` and are used
by both the LFO shapes and `osc bandlimit=none`, so the two agree
sample-for-sample for the shared shapes.

## D2 — Pulse width semantics

`pulse`/`square` default to `pw=0.5`. `pw` is accepted for every shape and
ignored by non-pulse shapes. It is clamped to the shared `0.01..=0.99` range at
evaluation time. Named signal-declaration LFOs store a static scalar `pw`; the
stateful DSP `lfo` block word evaluates `pw` per sample through the normal
modulation machinery, matching the oscillator.

## D3 — `osc bandlimit`

`osc` gains a static `bandlimit` option with exactly two values: `polyblep`
(default) and `none`. `none` removes only the BLEP/BLAMP corrections for `saw`,
`tri`, and `pulse` while preserving phase, pulse width (and its clamp), detune,
FM, hard sync, and amplitude. The option is accepted and ignored for waveforms
it cannot affect (`sine` and the noise colors). Unknown values are line-aware
compile errors. The option belongs to `osc` only; LFO output is not
band-limited, and no additional algorithms are implemented.
