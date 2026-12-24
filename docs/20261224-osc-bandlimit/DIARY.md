# Diary

This file is an append-only log of completed work for the milestone specified
in `PLAN.md`.

## Rules

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the implementing agent can pick up
  where it left off.

## 2026-12-24 22:43 UTC

Implemented all phases of `PLAN.md`.

### Shared periodic waveforms

- `src/signal.rs`: added `clamp_pw` and the ideal `ideal_sine`, `ideal_saw`,
  `ideal_pulse`, `ideal_tri` helpers (and the `PULSE_PW_MIN/MAX` bounds).
- Renamed `LfoShape::Square` to `LfoShape::Pulse`; `parse` accepts `square` as
  an alias. `LfoShape::value` now takes `pw` and ignores it for non-pulse
  shapes. `LfoRecipe` gained a `pw` field (default `0.5`).
- `parse_lfo` (`src/eval/signal.rs`) accepts a static scalar `pw`, rejecting
  duplicates and non-finite values.

### Stateful LFO pulse width

- `src/dsp/lfo.rs`: `LfoSpec` carries a `pw` `ModId` (default `0.5`);
  `Lfo::process(rate, pw)` evaluates the shape per sample with the shared clamp.
  The `lfo` block word accepts and modulates `pw`.

### Oscillator band-limit and alias

- `src/dsp/osc.rs`: added `BandLimit { PolyBlep, None }` and `OscWave` `square`
  alias handling. `Osc`/`OscSpec` carry a static `bandlimit`, threaded through
  the single-sample path, the constant static block, and the detuned static
  block. `bandlimit=none` renders through the shared ideal evaluators; the
  PolyBLEP/PolyBLAMP branches are unchanged. The filter is validated at compile
  time with a line-aware `unknown oscillator bandlimit '...'` error.
- `Osc::new` takes the band-limit mode directly (breaking change, as allowed by
  the plan); the compatibility constructor was not retained.

### Tests

- `src/dsp/osc.rs`: range checks now cover both band-limit modes; added
  `square`/`bandlimit` parsing, no-op-for-unaffected-waves, shared-evaluator
  equivalence with the stateful LFO, and a coherent-DFT alias-energy test
  (`saw`/`pulse` reduce by >10x, `tri` at least halves).
- `src/signal.rs`: updated LFO shape tests for `Pulse`, `pw`, and the alias.
- `src/eval/tests.rs`: added `osc`/LFO `square`-alias equivalence, named and
  block LFO width defaults/clamping/modulation, non-pulse no-op behavior, and
  `bandlimit` default/validation/no-op coverage.

### Documentation

- `README.md`: documented the shared periodic vocabulary, `square` alias, `pw`
  support and modulation, `osc bandlimit=polyblep|none` (default and no-op
  behavior), and the oscillator-noise vs LFO-random distinction.
- Updated the `osc` and `lfo` module docs.

### Verification

- `cargo test`: 584 lib + 44 CLI tests pass.
- `cargo clippy --all-targets -- -D warnings`: clean.
- Regression: all 35 `examples/*.ln` rendered with the pre-change and
  post-change binaries match byte-for-byte (0 of 35 differ).

## 2026-12-24 22:51 UTC

Corrected a post-review bug in the detuned `bandlimit=none` static block path.
The fast path used a single-step phase advance that did not wrap increments of
one cycle or more, allowing raw saw and triangle output to leave `[-1, 1]` at
high frequencies. It now uses the general `wrap_unit` phase update.

Added a regression test comparing the detuned static block renderer against the
sample-by-sample renderer for raw saw, triangle, and pulse output at high
frequencies. Clarified the shared-waveform documentation to qualify
sample-for-sample equivalence by matching phase, documented static versus
modulatable LFO pulse width, and fixed the two new formatting violations in the
feature tests.

## HANDOFF

No pending work. All `PLAN.md` requirements are implemented, tested, and
verified against the pre-change reference renders.
