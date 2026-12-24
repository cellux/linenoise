# Phases

This file turns `PLAN.md` (the milestone specification) into an ordered set of
implementable, independently testable phases.

- Progress is recorded separately in the append-only `DIARY.md`.
- Design decisions that stay in force across phases live in `DECISIONS.md`.

## Phase 1 — Shared ideal periodic waveforms

- Add the canonical ideal `sine`, `tri`, `saw`, and `pulse` helpers (with the
  shared `pw` clamp) to `src/signal.rs`.
- Rename `LfoShape::Square` to `LfoShape::Pulse`, accept `square` as a parse
  alias, and give `LfoShape::value`/`LfoRecipe` a `pw` argument/field.
- Update `parse_lfo` to accept a static `pw` (default `0.5`).

## Phase 2 — Stateful LFO pulse width

- Add a `pw` `ModId` to the DSP `lfo` block word, evaluated per sample and
  clamped by the shared evaluator; thread it through `Lfo::process`.
- Cover default/explicit widths, clamping, modulated widths, and no-op behavior
  on non-pulse shapes.

## Phase 3 — Oscillator band-limit and square alias

- Add `BandLimit { PolyBlep, None }` and thread a static `bandlimit` through
  the oscillator spec and every rendering path (single sample, static blocks,
  detuned blocks).
- Use the shared ideal evaluators for `bandlimit=none`; keep the existing
  PolyBLEP/PolyBLAMP code for `polyblep`.
- Accept `square` as an oscillator `wave` alias; leave phase advancement, PWM,
  detune, FM, sync, and amplitude untouched.

## Phase 4 — Tests and spectral verification

- Unit tests for aliasing, shared-evaluator equivalence, no-op behavior, and
  parsing.
- Integration tests for `square`/`pulse` equivalence in both LFO interfaces and
  the oscillator, LFO width defaults/clamping/modulation, band-limit validation
  and line-aware errors.

## Phase 5 — Documentation and regression

- Update the README shared-waveform vocabulary, alias, `pw`, and `bandlimit`
  behavior.
- Re-render every `examples/*.ln` with the pre-change and post-change binaries
  and confirm byte-for-byte equality.
