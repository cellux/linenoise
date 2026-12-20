# Extended Modular DSP Building Blocks

## 1. Objective

Expand Linenoise's synthesis and processing library across four modular pillars — **timbral shaping**, **space**, **dynamics**, and **stereo manipulation** — while keeping every building block self-contained behind the `DspSpec` / `DspProcessor` traits in `src/dsp/`, preserving full backwards compatibility with existing `.ln` scores, and maintaining deterministic, allocation-light per-sample rendering.

Deliverables:
1. **Language & compiler foundations:**
   - Duration-aware modulatable signal expressions (`b`, `s`, `ms`, and `N/D<unit>` fractional durations inside signal expressions) for modulated time parameters (`delay`, `comb`, `allpass`, `reverb`, `haas`).
   - `CompileCtx::const_mod_value` for tight static ring-buffer sizing when a duration parameter is constant, and `CompileCtx::expand_raw` for literal shorthand detection prior to signal parsing (`formant`).
   - `EnvEffect::SplitOne` for stack-splitting stereo blocks (`lr.split`, `ms.split`) so voice-lifetime propagation flows through both branches.
   - Updated `RESERVED_WORDS` in `src/score.rs` for all new DSP words (verified in sync with `dsp::BLOCKS` by a unit test).
2. **Timbral shaping (5 new blocks + 3 extensions):**
   - New: `fold`, `comb`, `allpass`, `formant`, `dcblock`.
   - Extensions: `filter` (`notch`, `hp24`, `bp24`, `ap12`), `osc` (`pink`, `brown`), `eq` (`type=peak|lowshelf|highshelf`).
3. **Space (2 new blocks + 1 extension):**
   - New: `reverb`, `diffuse`.
   - Extension: `delay` (modulatable `time` + optional `max` ceiling).
4. **Dynamics (4 new blocks + 1 extension):**
   - New: `limit`, `gate`, `transient`, `clip`.
   - Extension: `compress` (`knee`, `mix`, `sc.hpf`).
5. **Stereo manipulation (6 new words in 4 modules):**
   - New: `width`, `haas`, `lr.split` / `lr.merge`, `ms.split` / `ms.merge`.
6. **Documentation, tests, and examples:**
   - Unit tests per DSP module, evaluator integration tests, and CLI WAV smoke tests.
   - Updated `README.md` DSP table and prose.
   - Focused musical showcase examples in `examples/` exercising the new blocks cleanly without cramming everything into one patch.

Scope boundaries:
- **Backwards compatibility:** Every existing `.ln` score (including all 13 `examples/*.ln` files) must render bit-for-bit identically when new parameters are omitted. Existing defaults on `filter`, `osc`, `eq`, `delay`, and `compress` remain unchanged. (Note: the existing unit test `taps_reject_scalar_and_post_bus_use` in `src/eval/tests.rs` currently uses `delay time=$x` as its example of rejecting a tap in a scalar parameter; because `delay time` becomes modulatable, that assertion will be updated to use a parameter that remains scalar, such as `delay spread=$x`.)
- **Out of scope:** Generative CV logic (clock dividers, quantizers, CV-triggered internal envelopes, comparators), low-pass gates (`lpg`), and changes to the score-level bus graph or CLI interface.

---

## 2. Shared Language, Compiler, and DSP Infrastructure

### 2.1 Reserved Words (`src/score.rs`, `src/dsp/mod.rs`)

Add the 17 new built-in DSP words to `RESERVED_WORDS` in `src/score.rs`:
- `"fold"`, `"comb"`, `"allpass"`, `"formant"`, `"dcblock"`
- `"reverb"`, `"diffuse"`
- `"limit"`, `"gate"`, `"transient"`, `"clip"`
- `"width"`, `"haas"`, `"lr.split"`, `"lr.merge"`, `"ms.split"`, `"ms.merge"`

Because `util::is_identifier` already accepts dotted identifiers, `lr.split`, `lr.merge`, `ms.split`, and `ms.merge` parse as standard `BlockLine::Word` items with zero parser grammar changes, and `RESERVED_WORDS` prevents blocks from shadowing them. Add a unit test verifying that every block name registered in `dsp::BLOCKS` is present in `score::RESERVED_WORDS`.

### 2.2 Duration-Aware Signal Expressions (`src/signal_expr.rs`, `src/dsp/mod.rs`, `src/eval/compile.rs`)

Currently, `signal_expr::parse_signal_expr` parses unitless numeric expressions (plus optional note literals when `allow_notes = true`). To allow natural modulated durations such as `delay time=1/8b+~lfo*4ms`, `comb time=5ms+~lfo*1ms`, `reverb decay=2s+~env*3s`, or `haas time=12ms*~lfo`:

- Add `parse_duration_signal_expr(source: &str, bpm: f64, line: usize) -> Result<RawSignalExpr>` in `src/signal_expr.rs` (sharing the existing `Parser` with a `duration_bpm: Option<f64>` field, mutually exclusive with `allow_notes`).
- Duration literal parsing rules inside `parse_primary` when `duration_bpm = Some(bpm)`:
  1. After scanning a numeric literal `num`, check for an immediate unit suffix (`"ms"`, `'s'`, or `'b'`, not followed by another identifier byte):
     - `"ms"` -> `RawSignalExpr::Num(num * 0.001)`
     - `'s'` -> `RawSignalExpr::Num(num)`
     - `'b'` -> `RawSignalExpr::Num(num * 60.0 / bpm)`
  2. **Fractional duration shorthand (`N/D<unit>`):** If a numeric literal `num1` (with no unit) is immediately followed by `'/'`, speculatively look ahead (saving `self.pos`) for an unsigned numeric literal `num2` with an immediate unit suffix (`"ms"`, `'s'`, or `'b'`, not followed by another identifier byte) — e.g., `1/8b`, `3/16b`, `1/2s`, `5/2ms`:
     - If matched, fold the entire atom as `(num1 / num2) * unit_seconds` (returning `Error::at(line, "division by zero")` if `num2 == 0.0`).
     - If **not** matched (e.g., `1/2` with no trailing unit, or `1/~lfo`), **backtrack** `self.pos` to right before `'/'` so ordinary multiplicative division handles it cleanly.
     - This ensures `1/8b+~lfo*4ms` parses as `((1/8) * beat) + (~lfo * 0.004)` while `1/2` still parses as `0.5` seconds.
  3. Unitless numbers remain valid and represent **seconds** (so `~lfo*0.005`, `0.25`, or `$tap*0.01` compose freely with duration literals).
  4. Reject unknown alphabetic suffixes immediately following a number (consistent with existing `signal_expr` trailing-character checks).
  5. **Slide targets:** Because `parse_slide_target()` delegates to `parse_primary()` and `to_scalar_expr()` maps `RawSignalExpr::Num` -> `Expr::Num`, leaving `duration_bpm` active during `parse_slide_target()` enables duration literals inside slide targets (e.g., `delay time=~glide<1/8b`, `comb time=~glide<5ms`) automatically with zero changes to `expr::Expr`.
- Extend `CompileCtx` in `src/dsp/mod.rs` with three methods:
  - `fn expand_raw(&self, value: &str, line: usize) -> Result<String>`: expands `$` variables without calling `reject_sentinels` (used by `formant` to inspect literal vowel shorthand before falling back to `mod_signal`).
  - `fn mod_duration(&mut self, value: &str, line: usize) -> Result<ModId>`: expands `value` (preserving tap sentinels), parses with `parse_duration_signal_expr(&expanded, self.bpm, line)`, resolves signals, validates taps and `uses_post_forbidden`, and pushes to `self.mods`.
  - `fn const_mod_value(&self, id: ModId) -> Option<f64>`: attempts pure constant-folding of `&self.mods[id]` (returning `Some(val)` when the `ResolvedSignal` contains only `Num` and arithmetic operators and evaluates to a finite value without division by zero, otherwise `None`). Used by `delay`, `comb`, `allpass`, and `haas` to tighten buffer sizing and tail delay when `time` is constant.
- Add free helper `dsp::mod_duration_or_default(ctx, map, key, default_secs, line) -> Result<ModId>`.

### 2.3 Stack Split Envelope Propagation (`src/dsp/mod.rs`, `src/eval/compile.rs`)

Add `EnvEffect::SplitOne` to `src/dsp/mod.rs`:
- In `BlockCompiler::push_node`: `EnvEffect::SplitOne` clones the top entry of `self.env_stack` and pushes it (so both branches of `lr.split` and `ms.split` inherit the incoming signal's pre-bus envelope sources for voice-lifetime calculation).

### 2.4 Shared DSP Helpers and Low-Sample-Rate Safety (`src/dsp/mod.rs`)

- **Safe low-sample-rate clamping:** `ScopeEnv::output_settings` permits any `sr > 0`, and tests routinely run at `sr = 8` and `sr = 8000`. Rust's `f64::clamp(lo, hi)` panics whenever `lo > hi`. Every block in this plan must follow two invariants:
  - Frequency clamping: `let hi = 0.45 * sr; let lo = min_hz.min(hi); fc.clamp(lo, hi)`.
  - Dynamic `DelayLine` sizing: `let max_samples = (max_secs * sr).max(1.0); let capacity = max_samples.ceil() as usize + 4;` (guaranteeing `capacity >= 5`), with runtime delay samples clamped to `[1.0, max_samples]` (so `delay <= (capacity - 4) as f64` always).
- **`DelayLine::read_cubic`:**
  - Keep `DelayLine::read` (linear interpolation) unchanged for backwards-compatible static `delay` and `chorus`.
  - Add `DelayLine::read_cubic(&self, channel: usize, delay: f64) -> f64` using 4-point Catmull-Rom cubic Hermite interpolation over indices `i0 = i1 - 1, i1, i2 = i1 + 1, i3 = i1 + 2` (modulo `capacity`).
  - To prevent reading stale `buf[self.write]` data (which holds the oldest sample `capacity` samples ago before `write()`), `read_cubic` **falls back to linear `self.read(channel, delay)` whenever `capacity < 4 || delay <= 2.0 || delay > (capacity - 2) as f64`**.
- **dB conversion helpers:** Add `db_to_lin(db: f64) -> f64` (`10f64.powf(db / 20.0)`) and `lin_to_db(lin: f64) -> f64` (`20.0 * lin.max(1e-12).log10()`) shared by `compress`, `limit`, `gate`, `clip`, and `formant`.

---

## 3. Timbral Shaping Blocks

### 3.1 `fold` — West Coast Wavefolder (`src/dsp/fold.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `drive` | Mod | `1.0` | Clamped `>= 0.0` (input gain multiplier before folding) |
| `symmetry` | Mod | `0.0` | Clamped `[-1.0, 1.0]` (adds DC bias `0.5 * symmetry` before folding to generate even harmonics) |
| `mix` | Mod | `1.0` | Clamped `[0.0, 1.0]` |

- **Algorithm:**
  - Pure continuous triangle folder per channel:
    - `u = input[c] * drive + 0.5 * symmetry`
    - `t = wrap_unit((u + 1.0) * 0.25) * 4.0`
    - `y = if t < 2.0 { t - 1.0 } else { 3.0 - t }`
    - At `drive = 1.0`, `symmetry = 0.0`, and `|input[c]| <= 1.0`, `y == input[c]` (exact identity).
  - Blended 20 Hz 1-pole DC blocker (`r = (1.0 - TAU * 20.0 / sr).clamp(0.0, 0.9999)`):
    - Update `dc = y - dc_in[c] + r * dc_out[c]; dc_in[c] = y; dc_out[c] = dc;`
    - Blend smoothly from exact bypass at `symmetry == 0.0` to full DC blocking by `|symmetry| >= 0.05`: `blend = (symmetry.abs() * 20.0).min(1.0); wet = y + blend * (dc - y);`.
  - Output `(1.0 - mix) * input[c] + mix * wet`.

### 3.2 `comb` — Tuned Comb Filter / Karplus-Strong Resonator (`src/dsp/comb.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**
  - Delay source (at most one of `pitch`, `freq`, `time`; specifying more than one is a compile error):
    - `pitch` (Mod, note-aware `allow_notes = true`): MIDI note clamped `[0.0, 127.0]`, `delay_secs = 1.0 / midi_to_freq(pitch)`. Default when none of `pitch`/`freq`/`time` is supplied in pre-bus mode; `comb::compile` checks `if ctx.in_post()` **before** calling `ctx.default_voice_pitch(line)` so post-bus omission reports `"comb requires one of 'pitch', 'freq', or 'time' after bus"`.
    - `freq` (Mod): frequency in Hz, clamped `[min_hz, hi]` where `hi = 0.45 * sr` and `min_hz = 1.0_f64.min(hi)`, `delay_secs = 1.0 / freq`.
    - `time` (Mod duration): delay time in seconds, clamped `[0.0, max]`.
  - `feedback` (Mod, default `0.5`): strict stability check `(-0.99..=0.99).contains(&feedback)` (runtime error outside). Supports negative feedback for odd-harmonic hollow resonances.
  - `damp` (Mod, default `0.0`): clamped `[0.0, 1.0]`. 1-pole low-pass in the feedback path with capped pole `a = 0.95 * damp`: `lp[c] = (1.0 - a) * delayed + a * lp[c]` (`damp = 0.0` is exact undamped bypass; `damp = 1.0` heavily darkens highs without killing the fundamental).
  - `mix` (Mod, default `1.0`): clamped `[0.0, 1.0]`.
  - `max` (Scalar duration, optional, validated finite `[1ms, 2s]`):
    - Determine optional `static_delay_secs`: if `time` is constant -> `Some(t)` (validated `> 0.0 && <= 2.0`), if `freq` is constant -> `Some(1.0 / f.clamp(min_hz, hi))`, if `pitch` is constant -> `Some(1.0 / midi_to_freq(p.clamp(0.0, 127.0)))`, else `None`.
    - When `max` is omitted: defaults to `static_delay_secs.unwrap_or(0.125)` (125 ms covers all MIDI notes 0–127 down to MIDI 0 = 122.3 ms), clamped into `[0.001, 2.0]`.
    - When `max` is explicitly provided and `static_delay_secs` is `Some(d)` with `d > max`: compile error (`"comb delay exceeds 'max'"`).
- **Buffer sizing, algorithm, & tail:**
  - `max_samples = (max * sr).max(1.0)`, `capacity = max_samples.ceil() as usize + 4`.
  - Per sample, per channel:
    - `delay_samples = (delay_secs * sr).clamp(1.0, max_samples)`
    - `delayed = line.read_cubic(c, delay_samples)`
    - `lp[c] = (1.0 - a) * delayed + a * lp[c]`
    - `wet = input[c] + feedback * lp[c]`
    - Write `wet` into `line`.
    - Output `(1.0 - mix) * input[c] + mix * wet` (`feedback = 0` is exact identity; Karplus-Strong impulse is heard immediately at sample 0).
  - `tail_delay_samples`: `max_samples.ceil() as usize`.

### 3.3 `allpass` — Schroeder Delay All-Pass (`src/dsp/allpass.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `time` | Mod duration | `5ms` | Clamped `[1.0 / sr, max]` |
| `feedback` | Mod | `0.5` | Strict range `[-0.95, 0.95]` (runtime error outside) |
| `mix` | Mod | `1.0` | Clamped `[0.0, 1.0]` |
| `max` | Scalar duration | static `time` if const, else `100ms` | Validated finite `[0.1ms, 2s]`; compile error if explicit `max < static time` |

- **Buffer sizing, algorithm, & tail:**
  - If `time` is constant: validate `(0.0001..=2.0).contains(&t)` at compile time.
  - `max_samples = (max * sr).max(1.0)`, `capacity = max_samples.ceil() as usize + 4`.
  - Per sample, per channel:
    - `delay_samples = (time * sr).clamp(1.0, max_samples)`
    - `delayed = line.read_cubic(c, delay_samples)` (automatically falls back to linear `read` when `delay_samples <= 2.0`).
    - `v = input[c] + feedback * delayed`
    - `wet = delayed - feedback * v`
    - Write `v` into `line`.
    - Output `(1.0 - mix) * input[c] + mix * wet`.
  - Guarantees flat all-pass magnitude response for any `|feedback| < 1`.
  - `tail_delay_samples`: `max_samples.ceil() as usize`.

### 3.4 `formant` — Parallel Vowel Formant Filter (`src/dsp/formant.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `vowel` | Mod (or literal `a`/`e`/`i`/`o`/`u`) | `0.0` (`a`) | Clamped `[0.0, 4.0]`; interpolates formant frequencies logarithmically and gains linearly in dB across `0=a, 1=e, 2=i, 3=o, 4=u` |
| `shift` | Mod | `0.0` | Semitone frequency shift, clamped `[-24.0, 24.0]` (`ratio = 2^(shift/12)`) |
| `q` | Mod | `1.0` | Resonance multiplier, clamped `[0.25, 4.0]` |
| `mix` | Mod | `1.0` | Clamped `[0.0, 1.0]` |

- **Vowel literal shorthand:** Use `ctx.expand_raw(value, line)?` to inspect the expanded text without rejecting tap/voice sentinels. If the trimmed text is `"a"`, `"e"`, `"i"`, `"o"`, or `"u"`, emit `ctx.const_mod(0.0..=4.0)`; otherwise fall back to `ctx.mod_signal(value, line, false)?`.
- **Algorithm:**
  - 3 parallel stereo ZDF TPT-SVF bandpass stages (`F1`, `F2`, `F3`) using **peak-normalized** bandpass output `k * v1` (so each stage has 0 dB unity peak gain at its center frequency regardless of `Q`, keeping overall output bounded near unity and preserving the table's relative dB weights):
    - `a`: `(730 Hz, 0 dB, Q=8)`, `(1090 Hz, -4 dB, Q=10)`, `(2440 Hz, -12 dB, Q=12)`
    - `e`: `(530 Hz, 0 dB, Q=8)`, `(1840 Hz, -6 dB, Q=12)`, `(2480 Hz, -10 dB, Q=12)`
    - `i`: `(270 Hz, 0 dB, Q=8)`, `(2290 Hz, -8 dB, Q=12)`, `(3010 Hz, -12 dB, Q=14)`
    - `o`: `(570 Hz, 0 dB, Q=8)`, `(840 Hz, -6 dB, Q=10)`, `(2410 Hz, -14 dB, Q=12)`
    - `u`: `(300 Hz, 0 dB, Q=8)`, `(870 Hz, -10 dB, Q=10)`, `(2240 Hz, -16 dB, Q=12)`
  - Between adjacent vowel table entries `(v0, v1)` with `frac = vowel - floor(vowel)`:
    - Frequency: `f_k = f0 * (f1 / f0).powf(frac) * 2^(shift / 12)`, clamped to `[20.0_f64.min(0.45 * sr), 0.45 * sr]`.
    - Gain: interpolate linearly in **dB** (`db_k = db0 + (db1 - db0) * frac`), convert via `db_to_lin(db_k)`.
    - Q: `q_k = ((q0 + (q1 - q0) * frac) * q).clamp(0.5, 25.0)`.
  - Sum the 3 weighted peak-normalized bandpass outputs, multiply by `0.7` headroom factor (Wait: since F1/F2/F3 are well-separated in frequency, 0 dB F1 + -4..-10 dB F2 + -10..-16 dB F3 stays well within unity at any single frequency; no artificial attenuation needed beyond peak normalization `k * v1`), and blend `(1.0 - mix) * input + mix * wet`.

### 3.5 `dcblock` — High-Pass DC Offset Blocker (`src/dsp/dcblock.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**
  - `freq` (Scalar Hz, default `20.0`, validated finite and in `[1.0, 200.0]`).
- **Algorithm:**
  - Effective cutoff `fc = freq.min(0.45 * sr)`.
  - `r = (1.0 - TAU * fc / sr).clamp(0.0, 0.9999)`.
  - Per channel: `y = x - x_prev[c] + r * y_prev[c]; x_prev[c] = x; y_prev[c] = y;`.

### 3.6 `filter` Extensions (`src/dsp/filter.rs`)

Extend `FilterType` with four new modes (existing `lp12`, `lp24`, `hp12`, `bp12` are completely unchanged):
- `notch`: 12 dB ZDF SVF band-reject (`low + high`), followed by `saturate_frame(..., drive)`.
- `hp24`: Two cascaded 12 dB ZDF SVF high-pass stages with `k = 1.0 / q.sqrt()` per stage and inter-stage `saturate_frame(..., drive)` (exact dual of `lp24`).
- `bp24`: Two cascaded 12 dB ZDF SVF band-pass stages with `k = 1.0 / q.sqrt()` per stage and inter-stage `saturate_frame(..., drive)`.
- `ap12`: 12 dB ZDF SVF phase-shift all-pass (`x - 2.0 * k * band`), followed by `saturate_frame(..., drive)`. (Flat magnitude response across all frequencies when `drive = 0`, 360° phase shift centered at `fc`.)

Update `Svf`'s coefficient cache key from `last_lp24: bool` to `last_is_24: bool` (true for `Lp24 | Hp24 | Bp24`), and clamp cutoff safely via `let hi = 0.45 * sr; tracked.clamp(20.0_f64.min(hi), hi)`.

### 3.7 `osc` Extensions (`src/dsp/osc.rs`)

Extend `OscWave` with two deterministic colored noise waveforms:
- `pink`: Paul Kellet's 7-stage pinking filter driven by white `w = noise_sample()` in `[-1.0, 1.0]`:
  - `b0 = 0.99886 * b0 + w * 0.0555179`
  - `b1 = 0.99332 * b1 + w * 0.0750759`
  - `b2 = 0.96900 * b2 + w * 0.1538520`
  - `b3 = 0.86650 * b3 + w * 0.3104856`
  - `b4 = 0.55000 * b4 + w * 0.5329522`
  - `b5 = -0.7616 * b5 - w * 0.0168980`
  - `out = ((b0 + b1 + b2 + b3 + b4 + b5 + b6 + w * 0.5362) * 0.11).clamp(-1.0, 1.0)`
  - `b6 = w * 0.115926`
- `brown`: Leaky integrator driven by `w = noise_sample()`:
  - `brown = (brown + 0.02 * w) * 0.998`
  - `out = (brown * 3.5).clamp(-1.0, 1.0)`

Both reuse the existing `seed` / `rng` PRNG state (deterministic per voice/unison/node) and reset both `rng = seed` and their filter state (`b0..=b6 = 0.0`, `brown = 0.0`) on hard-sync wrap (`sync != 0`), matching `OscWave::Noise`. Existing `sine`, `tri`, `saw`, `pulse`, and `noise` are completely unchanged.

### 3.8 `eq` Extensions (`src/dsp/eq.rs`)

Add optional `type` (Scalar, default `"peak"`): `EqType::{Peak, LowShelf, HighShelf}`:
- `peak`: Existing RBJ peaking biquad (unchanged).
- `lowshelf` and `highshelf`: RBJ Audio EQ Cookbook shelf formulas parameterized by **`Q`** directly (`alpha = w0.sin() / (2.0 * q)`, `a = 10f64.powf(gain_db / 40.0)`, `two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha`), which is unconditionally finite for all `q > 0` (avoiding the negative-radicand `NaN` hazard of the slope `S` formula):
  - `LowShelf`:
    - `b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha)`
    - `b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0)`
    - `b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha)`
    - `a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha`
    - `a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0)`
    - `a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha`
  - `HighShelf`:
    - `b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha)`
    - `b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0)`
    - `b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha)`
    - `a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha`
    - `a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0)`
    - `a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha`

In all three modes, `gain = 0.0` achieves exact unity transfer response via pole-zero cancellation (`b_i / a0 == a_i / a0`, matching existing `peak` without clicking when `gain` crosses zero). Clamp `freq` safely via `let hi = 0.45 * sr; freq.clamp(20.0_f64.min(hi), hi)`. The post-biquad `TiltTone` works identically across all modes.

---

## 4. Space Blocks

### 4.1 `reverb` — Stereo Algorithmic Reverb (`src/dsp/reverb.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `decay` | Mod duration | `2s` | RT60 decay time in seconds, clamped `[0.05, 30.0]` |
| `size` | Scalar | `1.0` | Room scale factor, validated finite `[0.25, 2.0]` |
| `predelay` | Scalar duration | `0s` | Pre-delay before tank input, validated finite `[0s, 0.5s]` |
| `damp` | Mod | `0.4` | High-frequency absorption in tank, clamped `[0.0, 1.0]` |
| `mod` | Mod | `0.2` | Subtle tank delay-line modulation depth, clamped `[0.0, 1.0]` |
| `width` | Mod | `1.0` | Stereo decorrelation width of wet return, clamped `[0.0, 1.0]` |
| `mix` | Mod | `0.3` | Wet/dry balance, clamped `[0.0, 1.0]` |

- **Algorithm (8-line Stereo Hadamard FDN + Input Diffusion):**
  1. **Pre-delay:** If `predelay_samples = (predelay * sr).round() as usize > 0`, delay stereo `input` by `predelay_samples` frames via a `DelayLine` (capacity `predelay_samples + 2`); when `predelay_samples == 0`, bypass pre-delay allocation and pass `input` directly.
  2. **Input diffusion:** 4 cascaded stereo Schroeder all-pass stages on `[L, R]` with fixed base lengths `[4.77ms, 3.59ms, 12.73ms, 9.31ms]` (each clamped `>= 1.0` sample at `sr`) and fixed all-pass gain `g = 0.5`, smearing sharp transients before entering the tank.
  3. **8-line modulated FDN tank:**
     - Base delay lengths: `[29.5ms, 33.1ms, 37.3ms, 41.9ms, 46.7ms, 52.3ms, 58.7ms, 65.9ms]` multiplied by `size` and converted to samples, each clamped `base_i >= 1.0`.
     - Subtle sinusoidal LFO modulation per line at staggered rates `[0.31, 0.37, 0.43, 0.49, 0.53, 0.59, 0.67, 0.71]` Hz with safe depth `depth_i = (0.0008 * sr * mod).min(0.45 * (base_i - 1.0).max(0.0))` so `read_delay = base_i + depth_i * sin(...)` is guaranteed `>= 1.0` sample at every sample rate. Allocate each mono line with `capacity = (base_i + 0.0008 * sr).ceil() as usize + 4` and read via linear interpolation.
     - Per-line RT60 feedback gain `g_i = 10f64.powf(-3.0 * (base_i / sr) / decay)` (strictly `< 1.0` for all `decay > 0`, unconditionally stable).
     - Per-line 1-pole damping LP: `a = 0.85 * damp`, `lp[i] = (1.0 - a) * (d[i] * g_i) + a * lp[i]`.
     - Unitary 8×8 normalized Hadamard mixing matrix (`H_8 / sqrt(8)`, 24 adds/subs, zero allocations) applied to `lp[0..8]`.
     - **Stereo input injection:** inject diffused `L` into lines `0..4` with alternating signs `[+0.5, -0.5, +0.5, -0.5]` and diffused `R` into lines `4..8` with alternating signs `[+0.5, -0.5, +0.5, -0.5]` (avoiding Hadamard common-mode collapse and preserving input energy).
  4. **Stereo output taps & width:**
     - `wet_l = 0.25 * (d[0] + d[2] - d[4] - d[6])`
     - `wet_r = 0.25 * (d[1] - d[3] + d[5] - d[7])`
     - Apply M/S `width`: `m = 0.5 * (wet_l + wet_r)`, `s = 0.5 * (wet_l - wet_r) * width`, `wet = [m + s, m - s]`.
     - Output `(1.0 - mix) * input + mix * wet`.
- **Tail integration:** `tail_delay_samples` reports `(predelay_samples + max_tank_delay_samples).ceil() as usize`.

### 4.2 `delay` Extension — Modulatable Delay Time (`src/dsp/delay.rs`)

- **Parameters:**
  - `type` (Scalar, default `"stereo"`): `stereo`, `cross`, `pingpong` (unchanged).
  - `time` (**Mod duration**, default `0.5b`): compiled with `ctx.mod_duration(...)`.
    - **Static fast path (`ctx.const_mod_value(time)` returns `Some(t)`):** validate `(0.0001..=10.0).contains(&t)` at compile time (preserving the exact error `"delay time must be within [0.1ms, 10s]"`). If explicit `max` is omitted, size buffers tightly from `t` + `spread` and use linear `DelayLine::read`, yielding **bit-for-bit identical output** to existing scores. If explicit `max` is provided and `max < t`, compile error (`"delay 'max' must be at least 'time'"`).
    - **Dynamic modulated path (`ctx.const_mod_value(time)` is `None`):** use `max` (default `2s`, validated `[0.1ms, 10s]`) as the upper bound, clamp runtime `time` to `[0.0001, max]`, and read with `DelayLine::read_cubic` for smooth pitch-modulated sweeps.
  - `max` (Scalar duration, optional): validated finite `[0.1ms, 10s]`.
  - `spread` (Scalar duration, default `0s`, `[-5s, 5s]`): unchanged.
  - `feedback`, `tone`, `mix`: unchanged.
- **Buffer sizing & tail:**
  - Static path: `len = [len_l_samples.max(1.0), len_r_samples.max(1.0)]`, `capacity = len[0].max(len[1]).ceil() as usize + 2` (unchanged).
  - Dynamic path: `max_samples = ((max + spread.abs()) * sr).max(1.0)`, `capacity = max_samples.ceil() as usize + 4`; runtime channel delays `(t_l * sr).clamp(1.0, max_samples)` and `(t_r * sr).clamp(1.0, max_samples)`.
  - `tail_delay_samples`: `((max_time + spread.abs()) * sr).ceil() as usize`.

### 4.3 `diffuse` — Stereo All-Pass Diffuser (`src/dsp/diffuse.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `size` | Scalar | `1.0` | Delay length multiplier, validated finite `[0.1, 2.0]` |
| `decay` | Mod | `0.6` | All-pass feedback gain, strict range `[-0.85, 0.85]` (runtime error outside) |
| `mix` | Mod | `1.0` | Clamped `[0.0, 1.0]` |

- **Algorithm & tail:**
  - 4 cascaded stereo Schroeder all-pass stages with mutually prime L/R base delay lengths:
    - L: `[4.7ms, 9.3ms, 15.1ms, 22.9ms]`
    - R: `[5.3ms, 10.1ms, 16.3ms, 24.7ms]`
    - Each stage length scaled by `size * sr` and clamped `>= 1.0` sample (`capacity = len.ceil() as usize + 2`).
  - `tail_delay_samples`: sum of the 4 max stage lengths in samples.

---

## 5. Dynamics Blocks

### 5.1 `limit` — Lookahead Brickwall Peak Limiter (`src/dsp/limit.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `ceiling` | Mod | `-0.1` | Output ceiling in dB, clamped `[-60.0, 0.0]` |
| `gain` | Mod | `0.0` | Input drive gain in dB, clamped `[-24.0, 36.0]` |
| `release` | Scalar duration | `50ms` | Validated finite `>= 0s` |
| `lookahead` | Scalar duration | `2ms` | Validated finite `[0s, 20ms]` (`0s` = zero-latency instant limiter) |

- **Exact O(1) Brickwall Lookahead Algorithm:**
  - Apply input drive: `driven = [input[0] * db_to_lin(gain), input[1] * db_to_lin(gain)]`.
  - `ceil_lin = db_to_lin(ceiling)`, `p = driven[0].abs().max(driven[1].abs())`.
  - **When `L = (lookahead * sr).round() as usize == 0`:**
    - `target = if p > ceil_lin { ceil_lin / p } else { 1.0 }`
    - `env = if target < env { target } else { rel_coeff * env + (1.0 - rel_coeff) * target }`
    - Output `[(driven[0] * env).clamp(-ceil_lin, ceil_lin), (driven[1] * env).clamp(-ceil_lin, ceil_lin)]`.
  - **When `L > 0`:**
    - Delay `driven` by `L` frames in a fixed stereo ring buffer (`buf: Vec<Frame>` of length `L`, so `delayed = buf[pos]; buf[pos] = driven;`).
    - Maintain a monotonic decreasing sliding-window maximum deque (`VecDeque<(usize, f64)>`) of driven peaks `p` over window length `W = L + 1` (covering `[sample - L ..= sample]`, evicting front entries with `idx + L < sample`, popping back entries `<= p`, pushing `(sample, p)`).
    - Compute current required gain against the **live** `ceil_lin` (never stale even when `ceiling` is modulated): `target = if p_max > ceil_lin { ceil_lin / p_max } else { 1.0 }`.
    - Smooth `target` with a `W`-sample moving average (`ma_buf: Vec<f64>` of length `W`, initialized to `1.0`, maintaining an O(1) running sum recomputed directly from `ma_buf` every `W` samples to eliminate floating-point drift):
      - Because a peak `P` entering at sample `n` stays in the `W`-sample window for all `W = L + 1` samples `n..=n+L`, `smoothed` ramps down linearly over `L + 1` samples and is guaranteed `<= ceil_lin / P` on the exact sample `n + L` when `P` exits the delay buffer!
    - Combine with exponential release: `env = if smoothed < env { smoothed } else { rel_coeff * env + (1.0 - rel_coeff) * smoothed }`.
    - Apply gain and safety-clamp: `[(delayed[0] * env).clamp(-ceil_lin, ceil_lin), (delayed[1] * env).clamp(-ceil_lin, ceil_lin)]`.
  - `tail_delay_samples`: returns `L` so post-bus and `@master:` flush the lookahead buffer cleanly.

### 5.2 `gate` — Stereo-Linked Noise Gate / Downward Expander (`src/dsp/gate.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `threshold` | Mod | `-30.0` | Open threshold in dB, clamped `<= 0.0` |
| `range` | Mod | `-60.0` | Maximum attenuation floor in dB, clamped `[-120.0, 0.0]` |
| `ratio` | Mod | `10.0` | Downward expansion ratio, clamped `>= 1.0` |
| `attack` | Scalar duration | `1ms` | Validated finite `>= 0s` |
| `hold` | Scalar duration | `20ms` | Hold time before release begins, validated finite `>= 0s` |
| `release` | Scalar duration | `100ms` | Validated finite `>= 0s` |
| `sidechain` | Mod (optional) | omitted | External detector signal (same semantics as `compress sidechain=`) |

- **Algorithm:**
  - Initial state: `env = 0.0` (starts closed so quiet signals do not leak through on sample 0), `hold_counter = 0`.
  - Detector peak `p = sidechain.map(|v| v.abs()).unwrap_or_else(|| input[0].abs().max(input[1].abs()))`, `level_db = lin_to_db(p)`.
  - If `level_db >= threshold`: reset `hold_counter = hold_samples`, `target_gain = 1.0`.
  - Else if `hold_counter > 0`: decrement `hold_counter`, keep `target_gain = 1.0`.
  - Else: `under = threshold - level_db`, `atten_db = (-(ratio - 1.0) * under).clamp(range, 0.0)`, `target_gain = db_to_lin(atten_db)`. (At `ratio = 1.0`, `atten_db = 0.0` -> unity bypass; for `ratio > 1.0`, every 1 dB below threshold adds `(ratio - 1)` dB of attenuation, floored at `range`.)
  - Smooth `env`: `coeff = if target_gain > env { attack_coeff } else { release_coeff }; env = coeff * env + (1.0 - coeff) * target_gain;`.
  - Output `[input[0] * env, input[1] * env]`.

### 5.3 `transient` — Attack/Sustain Transient Shaper (`src/dsp/transient.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `attack` | Mod | `0.0` | Clamped `[-1.0, 1.0]` (`> 0` boosts transients, `< 0` softens transients) |
| `sustain` | Mod | `0.0` | Clamped `[-1.0, 1.0]` (`> 0` lifts tail/body, `< 0` tightens/shortens tail) |
| `speed` | Scalar | `1.0` | Envelope speed multiplier, validated finite `[0.25, 4.0]` (higher = faster response) |

- **Algorithm:**
  - Stereo-linked peak `p = input[0].abs().max(input[1].abs())`.
  - Three asymmetric peak followers (all time constants divided by `speed`):
    - `fast`: attack `0.5ms`, release `15ms`.
    - `med`: attack `12ms`, release `30ms`.
    - `slow`: attack `15ms`, release `250ms`.
  - Normalized attack & sustain envelopes in `[0.0, 1.0]`:
    - `atk_env = ((fast - med).max(0.0) / fast.max(1e-6)).clamp(0.0, 1.0)`
    - `sus_env = ((slow - fast).max(0.0) / slow.max(1e-6)).clamp(0.0, 1.0)`
  - When `attack == 0.0 && sustain == 0.0`: return `input` directly (exact identity, while keeping envelope followers updated).
  - Otherwise: `gain = db_to_lin(attack * 12.0 * atk_env + sustain * 12.0 * sus_env)`, output `[input[0] * gain, input[1] * gain]`.

### 5.4 `compress` Extensions (`src/dsp/compress.rs`)

Add three optional parameters while preserving bit-for-bit identical output when omitted:
- `knee` (Mod, default `0.0`, clamped `[0.0, 24.0]` dB):
  - Standard quadratic soft-knee transfer curve around `threshold`:
    - When `knee == 0.0` or `2.0 * over >= knee`: `gain_db = if over > 0.0 && ratio > 1.0 { -over * (1.0 - 1.0 / ratio) } else { 0.0 }` (matches existing hard-knee formula bit-for-bit).
    - When `2.0 * over <= -knee`: `gain_db = 0.0`.
    - Otherwise (inside the knee, `ratio > 1.0`): `x = over + 0.5 * knee`, `gain_db = -(1.0 - 1.0 / ratio) * x * x / (2.0 * knee)`.
- `mix` (Mod, default `1.0`, clamped `[0.0, 1.0]`): parallel compression blend `(1.0 - mix) * input[c] + mix * (input[c] * env * level)`.
- `sc.hpf` (Scalar Hz, default `0.0`, validated finite `[0.0, 0.45 * sr]`):
  - When `sc.hpf > 0.0`: filter the detector signal before peak calculation with a 1-pole high-pass (`alpha = 1.0 / (1.0 + TAU * sc_hpf / sr)`), recursion `y = alpha * (y_prev + x - x_prev)`.
  - Maintains 2-channel detector filter state (`x_prev: [f64; 2]`, `y_prev: [f64; 2]`) so both stereo self-detection (filtering `input[0]` and `input[1]` independently before taking `peak = y[0].abs().max(y[1].abs())`) and mono `sidechain` (filtering channel 0) work cleanly. Completely bypassed when `sc.hpf == 0.0`.

### 5.5 `clip` — Zero-Latency Soft Clipper (`src/dsp/clip.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `ceiling` | Mod | `0.0` | Output ceiling in dB, clamped `[-24.0, 0.0]` |
| `drive` | Mod | `0.0` | Input drive in dB, clamped `[-12.0, 24.0]` |
| `knee` | Mod | `0.2` | Softness in `[0.0, 1.0]` (`0.0` = hard clip at ceiling; `> 0` = C¹ smooth saturation starting at `(1 - knee) * ceiling`) |

- **Algorithm:**
  - `ceil = db_to_lin(ceiling)`, `g = db_to_lin(drive)`, `thresh = ceil * (1.0 - knee)`.
  - Per channel: `x = input[c] * g`, `ax = x.abs()`, `s = x.signum()`.
    - If `ax <= thresh`: `y = x` (exact linear pass-through below knee).
    - Else if `knee < 1e-6`: `y = s * ceil`.
    - Else: `excess = (ax - thresh) / (ceil - thresh)`, `y = s * (thresh + (ceil - thresh) * excess.tanh())`.
    - Final safety clamp `y.clamp(-ceil, ceil)` prevents 1-ULP IEEE-754 overshoot above `1.0` at `ceiling = 0.0`.

---

## 6. Stereo Manipulation Blocks

### 6.1 `width` — Mid-Side Width & Bass Mono (`src/dsp/width.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `amount` | Mod | `1.0` | Stereo width multiplier, clamped `[0.0, 2.0]` (`0.0` = mono, `1.0` = unity, `2.0` = doubled side) |
| `bass.mono` | Scalar Hz | `0.0` | Crossover frequency below which stereo is summed to mono; `0.0` = disabled; validated finite `[0.0, 500.0]` |

- **Algorithm:**
  - When `bass.mono == 0.0`: `m = 0.5 * (L + R)`, `s = 0.5 * (L - R) * amount`, output `[m + s, m - s]`. (Exact identity at `amount = 1.0`.)
  - When `bass.mono > 0.0`: effective cutoff `fc = bass_mono.min(0.45 * sr)`, `alpha = 1.0 - (-TAU * fc / sr).exp()`. Complementary 1-pole crossover (`lp[c] += alpha * (input[c] - lp[c])`, `hp[c] = input[c] - lp[c]` so `lp + hp == input` identically):
    - Low band: mono sum `lo_m = 0.5 * (lp[0] + lp[1])`.
    - High band: `hi_m = 0.5 * (hp[0] + hp[1])`, `hi_s = 0.5 * (hp[0] - hp[1]) * amount`.
    - Output `[lo_m + hi_m + hi_s, lo_m + hi_m - hi_s]`.

### 6.2 `haas` — Stereo Micro-Delay Widener (`src/dsp/haas.rs`)

- **Stack effect:** `( a -- out )` (`(1, 0)`, `EnvEffect::Preserve`)
- **Parameters:**

| Parameter | Type | Default | Domain / Clamping |
|---|---|---|---|
| `time` | Mod duration | `10ms` | Signed L/R offset clamped `[-30ms, 30ms]`: positive delays R, negative delays L, `0s` is exact identity |
| `mix` | Mod | `1.0` | Clamped `[0.0, 1.0]` |

- **Algorithm & tail:**
  - `max_samples = (0.030 * sr).max(1.0)`, `capacity = max_samples.ceil() as usize + 5`.
  - **Write-before-read ordering** (guarantees glitch-free sub-sample modulation smoothly across `time = 0` with zero stale-sample reads):
    - Write `input` into `line` first (so `input` sits at `write - 1`, i.e., delay `1.0`).
    - Compute `d = (time.abs() * sr).min(max_samples)`.
    - If `time > 0.0`: `wet = [input[0], line.read_cubic(1, 1.0 + d)]`.
    - Else if `time < 0.0`: `wet = [line.read_cubic(0, 1.0 + d), input[1]]`.
    - Else: `wet = input`.
    - Output `(1.0 - mix) * input + mix * wet`.
  - `tail_delay_samples`: if `ctx.const_mod_value(time)` returns `Some(t)`, `(t.abs().min(0.030) * sr).ceil() as usize`, else `max_samples.ceil() as usize`.

### 6.3 `lr.split` and `lr.merge` (`src/dsp/lr.rs`)

- **`lr.split`:**
  - **Stack effect:** `( stereo -- left right )` — `(need = 1, delta = +1)`, `EnvEffect::SplitOne`.
  - **Parameters:** none.
  - **Behavior:** pops `[L, R]`, pushes `[L, L]`, then pushes `[R, R]` (`right` is top of stack).
- **`lr.merge`:**
  - **Stack effect:** `( left right -- stereo )` — `(need = 2, delta = -1)`, `EnvEffect::MergeTwo`.
  - **Parameters:** none.
  - **Behavior:** pops `right`, pops `left`, pushes `[0.5 * (left[0] + left[1]), 0.5 * (right[0] + right[1])]`.
- **Round-trip:** `lr.split` followed by `lr.merge` is an exact identity for any stereo frame.

### 6.4 `ms.split` and `ms.merge` (`src/dsp/ms.rs`)

- **`ms.split`:**
  - **Stack effect:** `( stereo -- mid side )` — `(need = 1, delta = +1)`, `EnvEffect::SplitOne`.
  - **Parameters:** none.
  - **Behavior:** pops `[L, R]`, computes `m = 0.5 * (L + R)` and `s = 0.5 * (L - R)`, pushes `[m, m]`, then pushes `[s, s]` (`side` is top of stack, so processing only Side requires no `swap`).
- **`ms.merge`:**
  - **Stack effect:** `( mid side -- stereo )` — `(need = 2, delta = -1)`, `EnvEffect::MergeTwo`.
  - **Parameters:** none.
  - **Behavior:** pops `side`, pops `mid`, computes `m = 0.5 * (mid[0] + mid[1])` and `s = 0.5 * (side[0] + side[1])`, pushes `[m + s, m - s]`.
- **Round-trip:** `ms.split` followed by `ms.merge` is an exact identity for any stereo frame.

---

## 7. Error Handling and Edge Cases

All new errors must report the originating source line via `Error::at(line, ...)`:

1. **Duration signal expressions:**
   - Division by zero in fractional duration (`1/0b`) → compile error.
   - Invalid unit suffix (`5x`, `1/8x`) → compile error.
   - Non-finite runtime duration or division by zero in modulated `time`/`decay` → runtime error.
2. **Stability-critical feedback parameters (runtime error if out of bounds, matching existing `delay`/`phaser`/`chorus`):**
   - `comb feedback` outside `[-0.99, 0.99]` → runtime error.
   - `allpass feedback` outside `[-0.95, 0.95]` → runtime error.
   - `diffuse decay` outside `[-0.85, 0.85]` → runtime error.
3. **Compile-time parameter validation:**
   - `comb` specifying more than one of `pitch`, `freq`, `time` → compile error; omitting all three after `bus` → compile error; explicit `max < static delay` → compile error.
   - `allpass` or `delay` with explicit `max < static time` → compile error.
   - Out-of-domain or non-finite scalar params (`comb max`, `allpass max`, `delay max`, `reverb size`/`predelay`, `diffuse size`, `dcblock freq`, `limit release`/`lookahead`, `gate attack`/`hold`/`release`, `transient speed`, `compress sc.hpf`, `width bass.mono`) → compile error.
   - Unknown `filter type`, `osc wave`, or `eq type` → compile error.
   - Any parameters passed to `lr.split`, `lr.merge`, `ms.split`, `ms.merge` → compile error (`unknown parameter`).
   - Stack underflow on `lr.split`/`ms.split` (needs 1) and `lr.merge`/`ms.merge` (needs 2) → compile error.
4. **Low sample rates (`sr = 8`, `sr = 8000`):**
   - Every frequency clamp and delay buffer allocation must be panic-free at arbitrary positive `sr` (including `sr = 8`).
5. **Voice lifetime propagation:**
   - Envelopes routed through `lr.split`/`ms.split` and back via `lr.merge`/`ms.merge` (or taps) to a pre-bus `gain level` preserve full release/one-shot voice duration.
6. **Post-bus / `@bus:` tails:**
   - `reverb`, `comb`, `allpass`, `diffuse`, `delay`, `limit` (lookahead), and `haas` all report accurate `tail_delay_samples()` so post-bus and `@bus:` tails are never prematurely cut off.

---

## 8. Documentation & Examples

- Update `README.md`:
  - Add all new DSP words and extended parameters to the DSP words table.
  - Document duration literals inside modulated duration parameters (`delay time=1/8b+~lfo*4ms`, etc.).
  - Document `lr.split`/`lr.merge` and `ms.split`/`ms.merge` stereo stack workflows.
- Add concise, musical showcase `.ln` examples in `examples/` (keeping each example focused and pleasant to listen to rather than cramming everything into one patch):
  - `examples/westcoast.ln`: `fold`, `comb` (Karplus-Strong), `formant`, `dcblock`, `filter` (`notch`/`ap12`/`hp24`), `osc` (`pink`/`brown`), `eq` (`lowshelf`/`highshelf`).
  - `examples/space.ln`: `reverb`, modulated `delay`, `diffuse`, `allpass`, `width`, `haas`, `lr.split`/`lr.merge`, `ms.split`/`ms.merge`.
  - `examples/dynamics.ln`: `limit`, `clip`, `gate` (including sidechain rhythmic gating), `transient`, `compress` (`knee`, `mix`, `sc.hpf`), `@master:` mastering chain.

---

## 9. Acceptance Criteria

1. **Backwards compatibility:**
   - All existing unit tests (322, with only `taps_reject_scalar_and_post_bus_use` updated from `delay time=$x` to `delay spread=$x`) and CLI tests (36) pass.
   - All 13 existing `examples/*.ln` render bit-for-bit identically to before.
   - A unit test verifies every entry in `dsp::BLOCKS` is present in `score::RESERVED_WORDS`.
2. **Duration signal expressions:**
   - Unit tests verify `10ms`, `0.5s`, `1b`, `1/8b`, `3/16b`, `1/2` (backtracking ordinary division), `1/8b+~lfo*4ms`, `~glide<1/8b`, and error handling (`1/0b`, invalid suffixes, post-bus forbidden syntax).
3. **Per-block DSP unit tests (one test suite in each `src/dsp/*.rs`):**
   - `DelayLine::read_cubic`: matches `read` / stays glitch-free for `delay <= 2.0`, interpolates smoothly for `delay > 2.0`, never reads stale `buf[write]`.
   - `fold`: exact identity at `drive=1, symmetry=0` for `|x|<=1`, folds `drive>1` within `[-1, 1]`, symmetry produces even harmonics and stays DC-free.
   - `comb`: impulse response echoes at exact `1/freq` period, negative feedback alternates polarity, `damp` attenuates high frequencies without killing fundamental at `damp=1.0`, stays bounded; works at low `sr`.
   - `allpass`: flat unity RMS across frequencies, shifts phase, bounded.
   - `formant`: distinct spectral peaks across vowels `a`/`e`/`i`/`o`/`u`, stays near unity gain (peak-normalized `k * v1`), smooth morphing, finite under `shift` and `q` modulation, works at `sr = 8` and accepts tapped signals (`vowel=$tap`).
   - `dcblock`: removes constant DC offset while passing a 440 Hz sine at > 0.99 amplitude.
   - `filter`: `notch` rejects cutoff frequency while passing low/high, `hp24`/`bp24` show steeper roll-off than 12 dB, `ap12` preserves RMS amplitude while shifting phase.
   - `osc`: `pink` has more low-frequency energy than white, `brown` has steeper roll-off than `pink`, both deterministic per seed and bounded in `[-1, 1]`.
   - `eq`: `lowshelf` boosts/cuts lows without altering high frequencies, `highshelf` boosts/cuts highs without altering lows, `gain=0` is unity response, finite across full `q` range `[0.1, 20.0]`.
   - `reverb`: impulse produces finite, stereo-decorrelated decaying tail whose energy decays smoothly over `decay` RT60 and stays bounded; works at `sr = 8000` and with `predelay=0s` / `predelay>0s`.
   - `delay`: static `time` matches previous output bit-for-bit; modulated `time` produces smooth finite pitch-shifted echoes; `max` caps buffer safely.
   - `diffuse`: smears an impulse into a dense stereo burst while staying finite and bounded.
   - `limit`: output peak never exceeds `db_to_lin(ceiling)` on hot impulses/sines for both `lookahead=0ms` and `lookahead=2ms`; verifies lookahead ramps gain smoothly ahead of a step impulse rather than hard-clipping; handles dynamic `ceiling` modulation and flushes tail cleanly.
   - `gate`: starts closed, passes signals above `threshold`, attenuates quiet signals down toward `range`, respects `hold` time, and supports external `sidechain`.
   - `transient`: `attack=0, sustain=0` is exact identity; positive `attack` boosts percussive onset peak relative to sustain; negative `sustain` reduces tail level.
   - `compress`: `knee>0` gives smooth transition below threshold, `mix=0` is exact dry bypass, `sc.hpf` prevents low-frequency tones from triggering compression.
   - `clip`: exact identity below knee threshold, strictly bounded `<= ceiling` (even at `ceiling=0.0`) for hot inputs, smooth C¹ curve at knee.
   - `width`: `amount=0` produces identical L/R mono, `amount=1` is exact identity, `bass.mono` sums low frequencies to mono while keeping high frequencies wide.
   - `haas`: positive `time` delays R relative to L, negative delays L relative to R, `time=0` is exact identity, sweeping `time` smoothly across `0` is glitch-free.
   - `lr.split`/`lr.merge` & `ms.split`/`ms.merge`: exact round-trip identity on stereo frames; independent channel / side processing verified in `eval` tests; envelope lifetime preserved across splits.
4. **Evaluator, CLI, & quality checks:**
   - Integration tests in `src/eval/tests.rs` and `tests/cli.rs` verify end-to-end rendering of all new blocks, extensions, error diagnostics (with line numbers), post-bus tails, and all new `examples/*.ln` files render cleanly within `[-1.0, 1.0]`.
   - `cargo clippy --lib --bins -- -D warnings` passes with zero warnings.
