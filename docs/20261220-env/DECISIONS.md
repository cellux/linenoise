# Decisions

This file records the design decisions that shape the implementation of
milestones.

It is deliberately separate from `PHASES.md` (ordered work) and `DIARY.md`
(append-only progress log):

- A **phase** is finished and then never changes.
- A **decision** stays in force and is referenced by several phases until it is
  explicitly superseded.
- `DIARY.md` records *that* a decision was resolved, not the decision itself.

Decisions are never deleted. When a decision changes, mark the old one
`superseded by Dn` and add a new decision entry.

## D1 — `env` is the envelope constructor and `adsr` is its exact alias

`~NAME: env ...` and `~NAME: adsr ...` both compile to
`ResolvedSignal::Env(EnvelopeRecipe)` through one `parse_env`, so they share the
constructor list, parameter grammar, combination validation, and runtime
representation. Existing `adsr` scores are unchanged and there is a single
envelope code path. Like `adsr`, `env` remains rejected after `bus` and when
used with `<` / `>` slide syntax.

## D2 — One envelope shape with a mode

`EnvelopeRecipe { attack, attack_curve, hold, decay, decay_curve, mode }` is the
shared prefix `0 -> 1` (attack), flat `1.0` (hold), then `1 -> target` (decay).
`before_release(t, target)` interpolates to `target` and otherwise returns it.
`EnvelopeMode::Gated { sustain, release, release_curve }` passes `sustain` as
the target and holds it until the gate before releasing; `EnvelopeMode::OneShot`
passes `target = 0`, runs `attack -> hold -> decay`, and ignores the gate.
`hold` is therefore a first-class flat segment in both modes rather than a
gated-only concept.

## D3 — Parameter presence selects one of three families; validation is priority-ordered

The five parameters are all optional and order-independent. The presence of
`(A, H, D, S, R)` selects one of three families:

- **One-shot** — `decay`, with optional `attack` and `hold`: `D`, `AD`, `HD`,
  `AHD`.
- **Gated decay-sustain** — `decay` and `sustain`, with optional `attack`,
  `hold`, and `release`: `DS` … `AHDSR`.
- **Gated attack-release** — `release` without `decay`: `R`, `AR` (implicit
  `sustain = 1.0`, `decay = 0`).

Of the 32 subsets, 14 are valid. The 18 invalid ones are diagnosed at the
declaration line in the plan's priority order: none → `hold` without `decay` →
`sustain` without `decay` → `decay` + `release` without `sustain` → `attack`
alone. Defaults are `attack = 0s:lin`, `hold = 0s`, and, for gated envelopes,
`release = 0s:lin`.

## D4 — `hold` is a plain duration; one constant-duration evaluator

`attack`, `decay`, and `release` accept `DURATION[:CURVE]` with a `lin`/`exp`
curve; `hold` accepts a plain `DURATION` and rejects any curve suffix with
`env parameter 'hold' does not accept a curve modifier`. All four evaluate
through one shared constant-duration helper (`parse_timed_expr` + `eval_timed`,
no slots and no rests) that requires a finite non-negative `b`, `s`, or `ms`
value. The shared missing-unit diagnostic is now `a signal duration must have a
'b', 's', or 'ms' unit`.

## D5 — One-shot ignores the gate; gated releases from the current value

A one-shot envelope's shape is a function of time only: a gate shorter than the
shape leaves the tail ringing and a gate longer than the shape sits at `target`
(zero) once it finishes. A gated envelope releases from the value reached at
`t = gate` when the gate closes early — mid-attack, mid-hold, or mid-decay — and
a zero-length `release` drops straight to zero at the gate. Every segment is
guarded by `> 0.0` and `t < 0` returns `0.0`, so zero-length segments and
negative time never divide by zero or produce `NaN`.

## D6 — Voice lifetime is the maximum active envelope duration

`EnvelopeRecipe::duration(gate)` is `gate + release` for a gated envelope and
`attack + hold + decay` for a one-shot envelope.
`ResolvedSignal::max_env_duration` / `max_env_duration_with_amp` and
`SignalParam::max_env_duration` take the maximum over the referenced envelopes,
and `build_voice` sets `end = max(gate_seconds, first_onset + duration)`. For
the built-in `: sine` the maximum is taken over `amp`; for a block it is taken
over pre-bus `gain level` expressions only (following `$amp` when it is used),
so an unused command `amp=~env` does not extend a block voice. One-shot
envelopes can therefore extend the voice and the pattern's rendered length
beyond the logical duration, while envelopes used only in `pitch`, `transpose`,
or filters still do not extend it.

This generalizes and supersedes the gated-only `gate + max(release)` rule
recorded in `docs/20261220-signal-expressions/DECISIONS.md` (D6) and
`docs/20261220-synth-blocks/DECISIONS.md` (D13); for gated envelopes the result
is identical.

## D7 — Tied notes do not retrigger a one-shot envelope

Tied notes share a single voice and never restart its envelope. A one-shot
envelope triggers once at the first note's onset and runs its full
`attack + hold + decay`, while `gate` spans the tied group. This preserves the
existing rule that a tie updates scalar controls without restarting phase or
envelope.
