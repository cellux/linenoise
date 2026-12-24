# Plan: Unify Oscillator and LFO Waveforms

## Goal

Bring the `osc` and `lfo` waveform APIs closer together where their semantics are naturally shared. Both should support the same core periodic waveforms and waveform-specific controls; the important implementation difference is that `osc` may band-limit audio-rate waveforms while `lfo` evaluates the corresponding ideal control-rate shape.

Add an explicit `osc bandlimit=polyblep|none` option so users can choose the existing anti-aliasing path or intentionally use raw waveforms while retaining oscillator controls such as detune, FM, hard sync, pulse-width modulation, and amplitude.

## Current behavior

- `osc` accepts `sine`, `tri`, `saw`, `pulse`, `noise`, `pink`, and `brown` through `wave=`.
- `osc` defaults to `sine`; `pulse` defaults to `pw=0.5` and uses PolyBLEP corrections for its transitions. `saw` uses PolyBLEP and `tri` uses PolyBLAMP.
- `lfo` accepts `sine`, `tri`, `saw`, `square`, `rand.step`, and `rand.smooth` through `shape=`.
- `lfo` defaults to `sine`; its current `square` is a fixed 50%-duty bipolar shape and has no `pw` parameter.
- `osc` and `lfo` currently use separate waveform enums and evaluation paths.

## Decisions and target semantics

1. The shared periodic waveform set is `sine`, `tri`, `saw`, and `pulse`.
2. `square` is accepted by both commands as an alias of `pulse`.
3. `pulse` and `square` default to `pw=0.5`; an explicit `pw` overrides that default, so `square pw=0.25` is equivalent to `pulse pw=0.25`.
4. `lfo pw` behaves like `osc pw` and uses the same effective-width clamp of `0.01..=0.99`. The stateful DSP `lfo` block evaluates it as a time-varying modulation signal; named signal-declaration LFOs use a static scalar `pw` because their constructor arguments are prepared statically.
5. Shared waveform-generation controls are `phase`, `seed` where relevant, and `pw` for pulse/square. `pw` is accepted for every waveform and ignored for non-pulse waveforms, matching the oscillator's current parameter behavior. Domain-specific controls remain separate: oscillator pitch/frequency, detune, FM, sync, and amplitude remain `osc` controls; rate/period remains an `lfo` control.
6. `osc` retains `noise`, `pink`, and `brown`; `lfo` retains `rand.step` and `rand.smooth`. These are not part of the shared periodic-waveform contract.
7. `osc` gains a static `bandlimit` option with exactly two values:
   - `polyblep` (default): preserve the current band-limited implementation, including PolyBLEP for saw/pulse and PolyBLAMP for triangle;
   - `none`: bypass the band-limiting corrections for saw, triangle, and pulse while preserving all other oscillator behavior and controls.
8. `bandlimit` is accepted and ignored for waveforms whose output is unaffected by the setting, including sine and the noise variants.
9. An unknown `bandlimit` value is a line-aware compile error. The option applies only to `osc`; LFO output is not band-limited.
10. A future extension may add further selectable band-limiting algorithms, but this change will not implement them.

## Implementation approach

### Shared waveform representation

Refactor the waveform parsing/evaluation boundary so the common periodic waveforms have one canonical representation and matching phase conventions. Preserve the existing random/noise-specific behavior where it is not shared. Parse both `pulse` and `square` to the canonical pulse representation in both command paths.

Ensure the shared ideal waveform evaluator accepts pulse width for pulse/square and has the same output convention in both contexts. Keep `osc`'s band-limited evaluator as an additional rendering mode rather than changing the ideal waveform semantics.

### LFO changes

- Add `pulse` to the accepted LFO shapes and make `square` an alias of it.
- Add `pw` to both LFO interfaces with a default of `0.5`; accept it for every shape and ignore it for non-pulse shapes.
- For the stateful DSP block word, evaluate `pw` per sample using the same modulation machinery and clamp behavior as `osc`.
- For named signal-declaration LFOs, parse and store a static scalar `pw`, with the same clamp behavior at evaluation time.
- Preserve existing rate/period, phase, sync, free-phase, seed, and random-shape behavior.
- Update LFO parsing, recipe/state/spec data, processing, and tests for pulse width, aliases, and the distinction between static recipe width and modulated block width.

### Oscillator changes

- Add `square` as an alias for `pulse` in oscillator waveform parsing.
- Add and validate the static `bandlimit` parameter, defaulting to `polyblep`.
- Because breaking API changes are acceptable for this feature, update the public `Osc` constructor/API directly rather than retaining a compatibility constructor solely to preserve the old signature.
- Thread the selected mode through oscillator specs/processors and all rendering paths, including static blocks, dynamic processing, detuned sub-oscillators, FM, and hard sync.
- Ensure `none` removes only the BLEP/BLAMP correction and leaves phase advancement, pulse width (including its existing clamp), detune, FM, sync, and amplitude behavior intact.
- Accept and ignore `bandlimit` for unaffected waveforms.

### Tests

Add focused unit tests that:

1. Verify `pulse` and `square` parse identically for both `osc` and both LFO interfaces.
2. Verify default and explicit pulse widths, including static named-LFO widths, per-sample DSP-block LFO pulse-width modulation, no-op behavior on non-pulse shapes, and the shared clamp range.
3. Verify that, for matching phase/rate/frequency and pulse width, named/stateful LFO waveform evaluation and `osc bandlimit=none` produce equivalent samples for the shared waveforms where their timing models permit direct comparison.
4. Verify that invalid `bandlimit` values produce a line-aware compile error and that the setting is harmless for unaffected oscillator waveforms.
5. Compare deterministic spectral measurements of high-frequency saw, triangle, and pulse output with `bandlimit=polyblep` versus `bandlimit=none`, asserting substantial reduction of alias-producing energy rather than claiming mathematically zero energy.
6. Retain and adapt existing oscillator and LFO regression tests so current phase, shape, noise, sync, detune, and range guarantees remain covered.

The spectral tests may add an FFT crate as a development dependency if that makes the measurement clearer and less error-prone. Prefer coherent test frequencies/window lengths and compare energy in known harmonic/alias bins so the test remains deterministic and does not rely on arbitrary broadband thresholds.

### Documentation

Update the README and any relevant inline API/error documentation to describe:

- the shared periodic waveform vocabulary;
- `square` as the pulse alias;
- `pw` support and modulation for LFOs;
- `osc bandlimit=polyblep|none`, including the default and its no-op behavior for unaffected waveforms;
- the distinction between oscillator-only noise colors and LFO-only random shapes.

## Validation

Run formatting and lint checks, the complete Rust test suite, and focused tests for oscillator/LFO parsing and DSP behavior. Confirm that existing scores using `osc wave=pulse`, `lfo shape=square`, and all current oscillator/LFO parameters continue to compile and render consistently, apart from the intentional addition of LFO pulse-width behavior and the new oscillator option.

## Out of scope

- Additional band-limiting algorithms such as minBLEP, BLIT, oversampled tables, or ideal sinc reconstruction.
- Making oscillator noise colors and LFO random shapes share one semantic implementation.
- Adding oscillator-only controls such as detune, FM, hard sync, or amplitude to LFOs.
- Band-limiting LFO output.
