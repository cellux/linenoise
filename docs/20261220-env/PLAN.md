# Generic `env` Signal Constructor

## 1. Objective

Add a generic `env` time-varying signal constructor that handles straightforward combinations of `attack`, `hold`, `decay`, `sustain`, and `release` parameters—covering one-shot percussive shapes (`D`, `AD`, `HD`, `AHD`), gated decay-sustain shapes (`DS`, `ADS`, `HDS`, `AHDS`, `DSR`, `ADSR`, `HDSR`, `AHDSR`), and gated attack-release shapes (`R`, `AR`).

Retain `adsr` as an exact alias for `env`, sharing the same parser, validation rules, and runtime representation so existing scores continue to work unchanged.

Preserve all existing language, signal expression, modulation, instrument block, pattern, selection, playback, WAV export, and watch-mode behavior except where explicitly specified below.

## 2. Syntax and Parsing

### 2.1 Signal Constructors (`src/score.rs`)

Add `"env"` to `SIGNAL_CONSTRUCTORS`:

```rust
const SIGNAL_CONSTRUCTORS: &[&str] = &["env", "adsr", "slide", "lfo"];
```

Declaration syntax:

```text
~NAME: env PARAM=VALUE ...
~NAME: adsr PARAM=VALUE ...   # exact alias for `env`
```

Parse-time rules remain unchanged:
- The first whitespace-separated token after `~NAME:` must be in `SIGNAL_CONSTRUCTORS`.
- An empty body (`~e:`) or unknown constructor (`~e: foo ...`) remains a parse error at the declaration's line.
- Parameter tokens are validated at evaluation time when the signal is resolved in a command's dynamic scope (after `$NAME` variable expansion), matching `adsr`, `slide`, and `lfo`.

### 2.2 Parameters and Value Types (`src/eval.rs`)

`env` (and its alias `adsr`) accepts five named parameters in any order:

| Parameter | Syntax | Default when omitted (if valid) | Notes |
|---|---|---|---|
| `attack` | `DURATION[:CURVE]` | `0s:lin` | Finite non-negative duration (`s`, `ms`, `b`), optional `:lin` or `:exp` curve (default `lin`). |
| `hold` | `DURATION` | `0s` | Plain finite non-negative duration (`s`, `ms`, `b`). **Must reject `:CURVE` suffixes.** |
| `decay` | `DURATION[:CURVE]` | `0s:lin` (for `R`/`AR`) | Finite non-negative duration (`s`, `ms`, `b`), optional `:lin` or `:exp` curve (default `lin`). |
| `sustain` | `SCALAR` | `1.0` (for `R`/`AR`), N/A for one-shot | Finite scalar expression (negative and `> 1` values remain allowed, matching existing `adsr`). |
| `release` | `DURATION[:CURVE]` | `0s:lin` (for `DS`/`ADS`/`HDS`/`AHDS`) | Finite non-negative duration (`s`, `ms`, `b`), optional `:lin` or `:exp` curve (default `lin`). |

Parameter parsing rules:
- Every token after the constructor must have the form `NAME=VALUE`; tokens without `=` fail with `expected NAME=VALUE, found '<token>'`.
- Unknown parameter names fail with `unknown env parameter '<name>'`.
- Duplicate parameter names (e.g. `attack=0.1s attack=0.2s`) fail with `duplicate env parameter '<name>'` (consistent with `lfo` and DSP blocks).
- All parameter errors are reported at the signal declaration's line (`decl.line`).
- Duration expressions (`attack`, `hold`, `decay`, `release`) share one underlying constant-duration evaluator (`parse_timed_expr` + `eval_timed`, with no `&` slots, no rests, requiring a `b`, `s`, or `ms` unit, finite and `>= 0.0`):
  - `attack`, `decay`, and `release` use `curve_duration` (`params::parse_duration_curve` + shared evaluator).
  - `hold` checks for `:` first and rejects any curve modifier with `env parameter 'hold' does not accept a curve modifier`, then parses with `params::parse_timed_expr` + the same shared evaluator.
  - Update the missing-unit diagnostic in the shared evaluator from `"a signal duration must have a 'b' or 's' unit"` to `"a signal duration must have a 'b', 's', or 'ms' unit"`.
- `sustain` is parsed via `parse_scalar` (rejecting `&` slots and rests) and checked with `sustain.is_finite()`.
- Curves remain `Curve::Lin` and `Curve::Exp` (unchanged).
- Dynamic `$VAR` expansion happens on the entire declaration body before tokenizing, so both `~e: env decay=$d` and `~e: env $params` work in command scope.

### 2.3 Valid and Invalid Parameter Combinations

Let `(A, H, D, S, R)` denote the presence of `attack`, `hold`, `decay`, `sustain`, and `release`. Of the 32 possible subsets, **14 are valid** and **18 are rejected** at compile time:

#### Valid Combinations (14)

1. **One-shot** (`D` present, `S` absent, `R` absent) — 4 shapes:
   - `D`, `AD`, `HD`, `AHD`
   - `attack` defaults to `0s:lin`, `hold` defaults to `0s`.
   - Mode: `EnvelopeMode::OneShot`.
2. **Gated with decay and sustain** (`D` present, `S` present) — 8 shapes:
   - `DS`, `ADS`, `HDS`, `AHDS`, `DSR`, `ADSR`, `HDSR`, `AHDSR`
   - `attack` defaults to `0s:lin`, `hold` defaults to `0s`, `release` defaults to `0s:lin`.
   - Mode: `EnvelopeMode::Gated { sustain, release, release_curve }`.
3. **Gated without decay** (`R` present, `D` absent, `H` absent, `S` absent) — 2 shapes:
   - `R`, `AR`
   - `attack` defaults to `0s:lin`, `hold = 0s`, `decay = 0s:lin`, implicit `sustain = 1.0`.
   - Mode: `EnvelopeMode::Gated { sustain: 1.0, release, release_curve }`.

#### Rejected Combinations (18)

Evaluated in this priority order to produce clear, deterministic diagnostics at `decl.line`:

| Condition | Rejected subsets (count) | Diagnostic |
|---|---|---|
| None of `A, H, D, S, R` | empty (1) | `env requires at least one parameter` |
| `H` present without `D` | `H`, `AH`, `HR`, `AHR`, `HS`, `AHS`, `HSR`, `AHSR` (8) | `env parameter 'hold' requires 'decay'` |
| `S` present without `D` | `S`, `AS`, `SR`, `ASR` (4) | `env parameter 'sustain' requires 'decay'` |
| `D` and `R` present without `S` | `DR`, `ADR`, `HDR`, `AHDR` (4) | `env with 'decay' and 'release' requires 'sustain'` |
| `A` alone (`A` without `D` or `R`) | `A` (1) | `env with 'attack' requires 'decay' or 'release'` |

Total: `14 + 1 + 8 + 4 + 4 + 1 = 32` subsets accounted for exhaustively.

## 3. Envelope Representation and Evaluation (`src/signal.rs`)

### 3.1 Data Model

Extend `EnvelopeRecipe` with `hold` and an `EnvelopeMode` enum:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnvelopeMode {
    /// Holds `sustain` until `gate`, then releases over `release`.
    Gated {
        sustain: f64,
        release: f64,
        release_curve: Curve,
    },
    /// Runs `attack -> hold -> decay` (`0 -> 1 -> 1 -> 0`) ignoring `gate`.
    OneShot,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvelopeRecipe {
    pub attack: f64,
    pub attack_curve: Curve,
    pub hold: f64,
    pub decay: f64,
    pub decay_curve: Curve,
    pub mode: EnvelopeMode,
}
```

### 3.2 Evaluation Semantics (`EnvelopeRecipe::value(&self, t: f64, gate: f64) -> f64`)

Define the pre-release helper `before_release(&self, t: f64, target: f64) -> f64`:
1. If `t < 0.0`, return `0.0`.
2. If `self.attack > 0.0 && t < self.attack`, return `self.attack_curve.eval(t / self.attack)` (`0 -> 1`).
3. Let `after_attack = t - self.attack`.
4. If `self.hold > 0.0 && after_attack < self.hold`, return `1.0`.
5. Let `after_hold = after_attack - self.hold`.
6. If `self.decay > 0.0 && after_hold < self.decay`, return `1.0 + (target - 1.0) * self.decay_curve.eval(after_hold / self.decay)` (`1 -> target`).
7. Otherwise, return `target`.

Then `value(&self, t: f64, gate: f64) -> f64`:
- **`EnvelopeMode::OneShot`**:
  - Ignores `gate` completely; returns `self.before_release(t, 0.0)`.
  - Shape: `0 -> 1` during `attack`, flat `1.0` during `hold`, `1 -> 0` during `decay`, then `0.0` forever after `attack + hold + decay`.
- **`EnvelopeMode::Gated { sustain, release, release_curve }`**:
  - If `t < gate`, return `self.before_release(t, sustain)`.
  - Otherwise (`t >= gate`), let `start = self.before_release(gate, sustain)`.
    - If `release <= 0.0`, return `0.0`.
    - Let `progress = (t - gate) / release`.
    - If `progress >= 1.0`, return `0.0`.
    - Return `start + (0.0 - start) * release_curve.eval(progress)`.
  - Early gate-off during `attack`, `hold`, or `decay` releases smoothly from the level at `t = gate` (e.g. `1.0` if gate closes during `hold`, or the mid-attack/mid-decay value).
  - For `R` and `AR`, `sustain = 1.0`, `hold = 0.0`, `decay = 0.0`, so the envelope rises `0 -> 1` during `attack`, holds `1.0` until `gate`, and releases `start -> 0` over `release`.
  - For `DS`/`ADS`/`HDS`/`AHDS`, `release = 0.0`, so the envelope holds `sustain` until `gate` and drops to `0.0` at `t >= gate`.

Zero-length segment guarantees:
- Because every division is guarded by `self.attack > 0.0`, `self.decay > 0.0`, and `release > 0.0`, zero-length segments never divide by zero or produce `NaN`.
- Examples at `t = 0.0`:
  - `D` (`attack=0, hold=0, decay=0.5`): `1.0` at `t=0`, decays to `0.0` at `t=0.5`.
  - `D` with `decay=0`: `0.0` for all `t >= 0`.
  - `HD` with `hold=0.2, decay=0`: `1.0` on `[0, 0.2)`, `0.0` for `t >= 0.2`.
  - `R` with `gate > 0`: `1.0` on `[0, gate)`, decays `1 -> 0` over `[gate, gate + release)`.
  - `R` with `gate = 0, release > 0`: `before_release(0.0, 1.0) == 1.0`, releases `1 -> 0` over `[0, release)`.
  - `AR` with `attack > 0, gate = 0, release > 0`: `before_release(0.0, 1.0) == 0.0`, stays `0.0`.

### 3.3 Active Duration (`EnvelopeRecipe::duration(&self, gate: f64) -> f64`)

Each envelope reports its active duration from voice onset for a given voice `gate`:

```rust
pub fn duration(&self, gate: f64) -> f64 {
    match self.mode {
        EnvelopeMode::Gated { release, .. } => gate + release,
        EnvelopeMode::OneShot => self.attack + self.hold + self.decay,
    }
}
```

## 4. Integration with Signals, Voices, and Blocks (`src/eval.rs`)

### 4.1 Signal Resolution and Error Handling

- In `Evaluator::resolve_named_signal`:
  - Match `"env" | "adsr"` and delegate both to `self.parse_env(tokens, decl.line, bpm)?`.
- In `Evaluator::resolve_slide`:
  - Match `"env" | "adsr"` and return `Error::at(line, format!("signal '~{}' is an envelope, not a slide", name))`.
- Post-bus restriction (`uses_post_forbidden`):
  - Both `env` and `adsr` compile to `ResolvedSignal::Env(EnvelopeRecipe)`, so both remain automatically rejected after `bus` in instrument blocks.
- Signal arithmetic (`+`, `-`, `*`, `/`, unary `-`), dynamic variable scoping, division-by-zero checks, and non-modulatable parameter checks work identically with no extra special cases.

### 4.2 Voice Lifetime and Pattern Buffer Sizing

Replace `max_release` / `max_release_with_amp` on `ResolvedSignal` and `SignalParam` with:
- `ResolvedSignal::max_env_duration(&self, gate: f64) -> Option<f64>`
- `ResolvedSignal::max_env_duration_with_amp(&self, gate: f64, amp_dur: Option<f64>) -> Option<f64>`
- `SignalParam::max_env_duration(&self, gate: f64) -> Option<f64>`

In `CommandRecipe::build_voice`:
- `gate = gate_seconds - first.onset_seconds` (spanning the full tied note group).
- Compute `env_dur: Option<f64>`:
  - For built-in `: sine` (`self.dsp.is_none()`): `self.amp.max_env_duration(gate)`.
  - For instrument blocks (`Some(dsp)`): compute `amp_dur = self.amp.max_env_duration(gate)` and take the maximum of `dsp.pre_bus.mods[index].max_env_duration_with_amp(gate, amp_dur)` across all pre-bus `DspKind::Gain` nodes' `level` expressions (`node.mod_index(0)`). An unused command `amp=~env` still does not extend a block voice.
- Compute voice end time:
  ```rust
  let end_seconds = match env_dur {
      Some(dur) => gate_seconds.max(first.onset_seconds + dur),
      None => gate_seconds,
  };
  let end = to_sample_index(end_seconds * self.sample_rate, self.line)?;
  ```
- Consequences:
  - **Gated envelopes**: `first.onset_seconds + (gate + release) == gate_seconds + release >= gate_seconds`, preserving existing behavior exactly.
  - **One-shot longer than gate** (e.g. `dur=0.1s` with `~pluck: env decay=0.5s`, or a tiny positive `dur` that rounds to zero samples at low sample rate): voice extends to `first.onset_seconds + 0.5s`, and pattern `rendered_len` grows to contain the full tail while pattern `logical_duration` stays unchanged. Note that `dur` itself continues to require a strictly positive duration (`dur > 0`).
  - **One-shot shorter than gate** (e.g. `dur=1.0s` with `~pluck: env decay=0.2s`): voice still lives until `gate_seconds` (outputting `0.0` from `~pluck` after `0.2s`), so voices never terminate earlier than `gate`.
  - **Mixed envelopes** (e.g. `amp=~oneshot + ~gated`): voice lives until `max(gate, oneshot_dur, gate + gated_release)`.
  - **Non-amp envelopes** (used only in `pitch`, `transpose`, filter cutoff, etc.): do not extend voice lifetime on their own, matching existing `adsr` behavior.
  - **Tied notes**: tied notes share a single voice without restarting the envelope; a one-shot envelope triggers once at the first note's onset and runs for `attack + hold + decay`, while `gate` spans the tied group.

## 5. Documentation and Examples

- **`README.md`**:
  - Update the "Time-varying signals" section to introduce `env` as the envelope constructor (keeping `adsr` documented as an alias for `env`).
  - Document the five parameters (`attack`, `hold`, `decay`, `sustain`, `release`), noting that `hold` takes a plain duration without a curve suffix.
  - Document the three valid parameter families (one-shot `D`/`AD`/`HD`/`AHD`, gated decay+sustain `DS`..`AHDSR`, gated attack-release `R`/`AR`), early gate-off behavior, and the voice lifetime rule for both gated and one-shot envelopes.
  - Update all remaining `adsr`-specific prose references for consistency, including constructor lists (`env`, `adsr`, `slide`, `lfo`), tied-rest notes (line 428), slide-misuse rules (line 508), voice-lifetime rules (line 513), and the `examples/modulation.ln` description (line 639).
- **`examples/modulation.ln`**:
  - Update comments and example signal declaration to use `env` (preserving the example's sound and structure).
- **`examples/synth1.ln`**:
  - Keep `examples/synth1.ln` unchanged so its rendered audio stays identical and it serves as an end-to-end regression test for the `adsr` alias.

## 6. Testing and Acceptance Criteria

All existing tests must pass (`cargo test`), with the following existing test updates:
- Update the three existing `EnvelopeRecipe` struct-literal tests in `src/signal.rs` (`envelope_segments_and_endpoints`, `release_starts_from_the_current_value`, and `zero_length_segments_do_not_divide_by_zero`) to the new `EnvelopeRecipe` / `EnvelopeMode` structure while preserving all their assertions.
- Update the one legacy test in `src/eval.rs` that asserted `adsr` rejects a missing `release` (`render("~env: adsr attack=0s:lin decay=0s:lin sustain=1\n: sine amp=~env\n").is_err()`) to reflect that `ADS` is now valid, and replace it with comprehensive invalid-combination tests.

New unit and integration tests must verify:

1. **Parser (`src/score.rs`)**:
   - `~e: env ...` and `~e: adsr ...` both parse as `Statement::Signal`.
   - `~e:` (empty) and `~e: unknown ...` remain parse errors.
2. **Envelope math (`src/signal.rs`)**:
   - One-shot shapes (`D`, `AD`, `HD`, `AHD`) hit exact segment endpoints, follow `lin` and `exp` curves, return `0.0` after `attack + hold + decay`, and ignore `gate` (both `gate < total` and `gate > total`, including `gate == 0`).
   - Gated decay+sustain shapes (`DS`, `ADS`, `HDS`, `AHDS`, `DSR`, `ADSR`, `HDSR`, `AHDSR`) hit exact segment endpoints, hold `1.0` during `hold`, sustain until `gate`, release from `sustain` (or `0.0` immediately when `release == 0`).
   - Early gate-off during `attack`, during `hold` (releasing from `1.0`), and during `decay` (releasing from mid-decay value).
   - Gated attack-release shapes (`R`, `AR`) hold `1.0` until `gate` and release from current value (including early gate-off mid-attack and `gate == 0`).
   - Zero-length segments (`attack=0`, `hold=0`, `decay=0`, `release=0`) and negative `t` never divide by zero or return `NaN`.
   - `EnvelopeRecipe::duration(gate)` returns `attack + hold + decay` for `OneShot` and `gate + release` for `Gated`.
3. **Validation & combination matrix (`src/eval.rs`)**:
   - All 14 valid parameter combinations succeed for `env` (and representative forms succeed via the `adsr` alias, including `~e: adsr decay=0.1s` and `~e: adsr attack=0.1s hold=0.05s decay=0.1s sustain=0.5 release=0.2s`).
   - All 18 invalid parameter combinations fail with the expected diagnostic at the declaration line.
   - `hold=0.1s:lin` and `hold=0.1s:exp` fail with the no-curve diagnostic.
   - Duplicate parameters (e.g. `attack=0.1s attack=0.2s`), unknown parameters, malformed tokens without `=`, negative durations, unitless durations, `&` slot references in arguments, and non-finite `sustain` all fail.
   - Dynamic `$var` expansion inside `env` declarations works.
   - Using an `env` signal with slide syntax (`~e<C4`, `~e>C4`) or after `bus` in an instrument block fails with the existing envelope diagnostics.
4. **Rendering & voice lifetime (`src/eval.rs` and `tests/cli.rs`)**:
   - One-shot `env` in `amp` longer than `dur` (including a tiny positive `dur` that rounds to a zero-sample gate, e.g. `sr=8` with `dur=0.01s`) extends voice rendering and pattern `rendered_len` to `attack + hold + decay` without changing pattern `logical_duration`.
   - One-shot `env` in `amp` shorter than `dur` keeps the voice alive until `gate` while outputting silence after `attack + hold + decay`.
   - Mixed one-shot + gated envelopes in `amp` (e.g. `amp=~pluck + ~pad`) extend voice lifetime to `max(gate, oneshot_dur, gate + release)`.
   - One-shot `env` in an instrument block's pre-bus `gain level` (directly or via `$amp`) extends voice lifetime; an unused command `amp=~pluck` does not.
   - One-shot `env` used only in `pitch` or `transpose` does not extend voice lifetime on its own.
   - Tied notes with a one-shot `env` do not retrigger on tied notes.
   - End-to-end CLI render test with `env` shapes (one-shot `AHD`/`D` and gated `AR`/`AHDSR`) succeeds and produces expected non-silent WAV output.
