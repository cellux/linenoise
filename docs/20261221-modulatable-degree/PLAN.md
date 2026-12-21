# Modulatable `degree` and Fractional Scale Degrees

## 1. Objective

Make the command-level `degree` parameter a full modulatable signal expression
with smooth piecewise-linear degree-to-MIDI mapping, bringing `degree` to parity
with `pitch`, `transpose`, and `amp`:

1. **Smooth piecewise-linear degree-to-MIDI mapping (`src/scale.rs`):**
   - Keep `degree_to_midi(effective: &[u32], root: f64, degree: i64, transpose: f64) -> f64`
     for exact integer degree lookup.
   - Add `degree_f64_to_midi(effective: &[u32], root: f64, degree: f64) -> Option<f64>`
     for any finite real degree within `[-(2^53 - 1), 2^53 - 1]` (`MAX_EXACT_INT`),
     linearly interpolating in MIDI semitones between `floor(degree)` and
     `floor(degree) + 1`.
   - Integer degrees return exact `degree_to_midi` values with zero floating-point
     drift; fractional degrees (positive and negative, across octave boundaries,
     on 1-note scales, and on chromatic scales) interpolate smoothly between
     adjacent scale notes.
2. **Make `degree` modulatable (`src/builtin.rs`, `src/eval/evaluator.rs`, `src/eval/command.rs`, `src/eval/signal.rs`):**
   - Update `degree` in `BUILTINS` (`src/builtin.rs`) from `ValueType::Integer` /
     `modulatable: false` to `ValueType::Number` / `modulatable: true`.
   - Parse `degree` via `Evaluator::parse_signal_param` with `allow_notes = false`
     (so note literals like `C4` remain rejected, while fractional numbers,
     `&slots`, `~env`/`~adsr`, `~lfo`, `~slide` (`<`/`>`), arithmetic, and `.`
     rests all work identically to `transpose`).
   - Add `SignalTrack::Degree { inner, root, offsets }` (`src/eval/signal.rs`)
     for dynamic `degree` tracks, while folding purely scalar/slot `degree`
     tracks (`Const` / `Scalar`) directly to MIDI at voice build time so
     non-modulated scores incur zero per-sample overhead.
   - Preserve all existing voice rules: `pitch` and `degree` remain mutually
     exclusive, `transpose` still adds semitones on top of the mapped MIDI pitch,
     envelopes in `degree` do **not** extend voice lifetime on their own, and
     rests / tied rests hold `degree` slots and slide targets independently while
     envelopes keep running.
3. **Clean up dead `StepExpr` / `parse_step_expr` (`src/params.rs`, `src/eval/evaluator.rs`, `src/eval/command.rs`):**
   - With `degree` using `SignalParam`, `tie` is the sole remaining caller of
     `StepExpr` (and `parse_tie_expr` never produces `StepExpr::Rest`).
   - Simplify `parse_tie_expr` to return `Result<Expr>`, change
     `CommandRecipe::tie` to `Expr`, and remove `StepExpr` and `parse_step_expr`.
4. **Tests and documentation (`README.md`, `src/scale.rs`, `src/builtin.rs`, `src/eval/tests.rs`, `tests/cli.rs`):**
   - Update `README.md` (Chapters 3, 4, and 5) and outdated comments in
     `src/signal_expr.rs` and `src/eval/tests.rs`.
   - Add thorough unit, evaluator, and CLI tests covering fractional degrees,
     slides (`degree=~glide<&melody`), envelopes, LFOs, tied rests, combinations
     with `transpose` and `filter track=`, and error cases.

Scope boundaries:
- **Intentional behavior changes:**
  1. Fractional scalar degrees (e.g., `degree=0.5`, `degree=1/2`, `degree=-0.5`)
     are now valid and interpolate piecewise-linearly between adjacent scale
     notes instead of failing with `"degree must be an integer..."`.
  2. `~` signal references (`~env`, `~adsr`, `~lfo`, `~slide`) are now valid in
     `degree` (and `builtin::is_modulatable("degree")` is now `true`).
- **Public API note:** `params` and `scale` are `pub mod` in `src/lib.rs`.
  Removing `params::StepExpr` / `params::parse_step_expr` (changing
  `params::parse_tie_expr` to return `Result<Expr>`) and adding
  `scale::degree_f64_to_midi` are internal-to-workspace public module updates
  (no external callers exist in the workspace).
- **Out of scope:** Quantized/stepped degree modulation (e.g., a scale quantizer
  DSP word or modifier), making `degree` bindable globally or inside instrument
  blocks (`degree` stays `ScopePolicy::LocalOnly` and in `TIMING_BUILTINS`), or
  enabling note-name literals in `degree`.

---

## 2. Real-Valued Scale Degree Mapping (`src/scale.rs`)

Add `degree_f64_to_midi` alongside the existing integer `degree_to_midi`:

```rust
/// Map a real scale degree through `effective` offsets and a root MIDI value,
/// linearly interpolating in semitones between `floor(degree)` and
/// `floor(degree) + 1`.
///
/// Returns `None` when `degree` is non-finite or outside
/// `[-(2^53 - 1), 2^53 - 1]` (`MAX_EXACT_INT`). Integer degrees return the
/// exact same value as [`degree_to_midi`].
pub fn degree_f64_to_midi(effective: &[u32], root: f64, degree: f64) -> Option<f64> {
    if !degree.is_finite() || degree.abs() > crate::util::MAX_EXACT_INT {
        return None;
    }
    let lo = degree.floor() as i64;
    let frac = degree - lo as f64;
    let midi_lo = degree_to_midi(effective, root, lo, 0.0);
    if frac == 0.0 {
        return Some(midi_lo);
    }
    let midi_hi = degree_to_midi(effective, root, lo + 1, 0.0);
    Some(midi_lo + (midi_hi - midi_lo) * frac)
}
```

Key properties:
- `|degree| <= MAX_EXACT_INT` (`9_007_199_254_740_991.0`) guarantees both `lo`
  and `lo + 1` fit in `i64` with wide headroom, preventing integer overflow.
- `frac == 0.0` short-circuits directly to `midi_lo` (exact match with integer
  `degree_to_midi`).
- Tiny negative values like `-1e-20` where `floor = -1` and `frac = 1.0` in
  `f64` evaluate to `midi_lo + (midi_hi - midi_lo) * 1.0 == midi_hi` (continuous
  at `0`).
- Works for 1-note scales (`scale=0`, where `midi_hi - midi_lo == 12.0`),
  chromatic scales (`midi_hi - midi_lo == 1.0` everywhere), negative degrees
  (`-0.5` in C major is `59.5`, midway between `B3 = 59` and `C4 = 60`), and
  octave wraps (`6.5` in C major is `71.5`, midway between `B4 = 71` and
  `C5 = 72`).

---

## 3. Builtin Registry & `StepExpr` Cleanup (`src/builtin.rs`, `src/params.rs`)

### 3.1 Builtin Metadata (`src/builtin.rs`)

Update the `degree` entry in `BUILTINS`:
- `ty: ValueType::Number` (was `ValueType::Integer`)
- `modulatable: true` (was `false`)
- `policy: ScopePolicy::LocalOnly` and `default: None` remain unchanged.

Update `builtin::tests::pitch_amp_and_transpose_are_modulatable` to verify
`is_modulatable("degree")` is `true` (while `dur`, `step`, `bpm`, `tie`, etc.
remain `false`).

### 3.2 Simplify `tie` Parsing (`src/params.rs`)

- Remove `StepExpr` and `parse_step_expr` from `src/params.rs`.
- Change `parse_tie_expr(value: &str, line: usize) -> Result<Expr>`:
  ```rust
  pub fn parse_tie_expr(value: &str, line: usize) -> Result<Expr> {
      if value == "." {
          return Err(Error::at(line, "'.' is not a valid tie value"));
      }
      expr::parse_expr(value, line)
  }
  ```
- Update the `step_expressions` unit test in `src/params.rs` to test
  `parse_tie_expr` directly.

---

## 4. Evaluator, Command Recipe, and Signal Track Integration

### 4.1 `SignalTrack::Degree` (`src/eval/signal.rs`)

Add a `Degree` variant to `SignalTrack`:

```rust
    /// Scale-degree mapping: evaluates `inner` as a real scale degree and
    /// maps it piecewise-linearly to MIDI pitch through `offsets` and `root`.
    Degree {
        inner: Box<SignalTrack>,
        root: f64,
        offsets: Arc<[u32]>,
    },
```

In `SignalTrack::eval`:

```rust
    SignalTrack::Degree {
        inner,
        root,
        offsets,
    } => {
        let degree = inner.eval(sample, elapsed, score_seconds, refs, line, taps)?;
        crate::scale::degree_f64_to_midi(offsets, *root, degree).ok_or_else(|| {
            Error::at(
                line,
                "degree must be a finite number within the exactly representable range",
            )
        })?
    }
```

Because `voice.pitch` holds this `SignalTrack`, every downstream pitch consumer
automatically receives the smooth mapped MIDI pitch without any further changes:
- `SignalTrack::VoicePitch` (`$pitch` in blocks, `osc` default pitch, `comb`
  default pitch)
- `SampleEval::voice_pitch` (`filter track=`)
- `transpose` and `bus` unison (`refs.pitch_offset`), which add semitones on top
  of `voice.pitch`.

### 4.2 `Evaluator::prepare_command` (`src/eval/evaluator.rs`)

- Parse `degree` via `parse_signal_param`:
  ```rust
  let degree = match degree_source {
      Some((source, source_line)) => {
          Some(self.parse_signal_param(&source, source_line, scope, bpm, "degree")?)
      }
      None => None,
  };
  ```
  *(Note: `parse_signal_param` passes `allow_notes = (name == "pitch")`, so note
  literals are rejected in `degree`, while `.` produces `SignalParam::Rest` and
  all `~` signals, slides, and `&slots` resolve in the command scope.)*
- Collect `degree_refs` with `degree.as_ref().map(SignalParam::slots).unwrap_or_default()`.
- Parse `tie` as `Expr` (`None => Expr::Num(0.0)`), collecting `tie.slots()`.
- Store `scale_offsets: Arc<[u32]>` via `Arc::from(scale.mode_offsets(mode))`.

### 4.3 `CommandRecipe` (`src/eval/command.rs`)

- Change field types:
  - `pub degree: Option<SignalParam>` (was `Option<StepExpr>`)
  - `pub tie: Expr` (was `StepExpr`)
  - `pub scale_offsets: Arc<[u32]>` (was `Vec<u32>`)
- Update `tie_at`: evaluate `expr::eval(&self.tie, self.line, &resolve)?`.
- Remove `degree_at`.
- Update `note_is_rest`:
  ```rust
  if let Some(degree) = &self.degree {
      if degree.has_rest_at(index, &self.degree_map) {
          return Ok(true);
      }
  }
  ```
- Update `materialize`: replace `self.degree_at(index)?;` with:
  ```rust
  if let Some(SignalParam::Expr(signal)) = &self.degree {
      signal.validate_scalars_at(index, &self.degree_map, line)?;
  }
  ```
  This eagerly catches scalar division-by-zero (`degree=1/0`, `degree=~env/0`)
  and non-finite scalar/slide-target results even on rest or zero-sample steps,
  matching `pitch`, `transpose`, and `amp`.
- Change `ResolvedSignal::is_pure` and `ResolvedSignal::eval_scalar` in
  `src/eval/signal.rs` from private to `pub(crate)` so `build_pitch_track` can
  fold any pure scalar/slot `degree` expression (including tied compound
  expressions such as `degree=&0+7` with `&t: 01`) directly into MIDI
  breakpoints.
- Update `build_pitch_track`:
  ```rust
  if let Some(degree) = &self.degree {
      let is_rest = |index: usize| degree.has_rest_at(index, &self.degree_map);
      let signal = match degree {
          SignalParam::Rest => return Ok(SignalTrack::Const(0.0)),
          SignalParam::Expr(signal) => signal,
      };
      if signal.is_pure() {
          let mut points = Vec::new();
          for &index in group {
              if is_rest(index) {
                  continue;
              }
              if let Some(value) = signal.eval_scalar(index, &self.degree_map, self.line)? {
                  let midi = degree_f64_to_midi(&self.scale_offsets, self.root, value)
                      .ok_or_else(|| {
                          Error::at(
                              self.line,
                              "degree must be a finite number within the exactly representable range",
                          )
                      })?;
                  points.push((notes[index].onset_sample, midi));
              }
          }
          return Ok(match points.as_slice() {
              [] => SignalTrack::Const(0.0),
              &[(_, value)] => SignalTrack::Const(value),
              _ => SignalTrack::Scalar(points),
          });
      }
      let track = self.build_track(
          signal,
          group,
          notes,
          gate_seconds,
          &self.degree_map,
          &is_rest,
      )?;
      return Ok(SignalTrack::Degree {
          inner: Box::new(track),
          root: self.root,
          offsets: Arc::clone(&self.scale_offsets),
      });
  }
  ```
  Key properties:
  - Every purely scalar or slot-backed `degree` expression—including tied
    compound expressions like `degree=&0+7` with `&t: 01`—folds directly to
    `SignalTrack::Const(midi)` / `SignalTrack::Scalar(midi_points)`, preserving
    the exact zero-overhead fast path and eager voice-build range validation
    for all non-modulated scores (and the `Const` fast path in
    `SampleEval::voice_pitch` / `SignalTrack::VoicePitch`).
  - Dynamic `degree` tracks (`~glide`, `~env`, `~lfo`, or any combination like
    `degree=~glide<&0+~env*2`) stay in degree space through `build_track` and
    wrap in `SignalTrack::Degree`, which maps to MIDI per sample.
  - Because `build_voice` only collects lifetime envelopes from amplitude
    lifetime mods (`gain`, `osc amp=`), envelopes in `degree` never extend
    voice lifetime on their own.

---

## 5. Documentation Updates (`README.md` & Comments)

- **`README.md`:**
  - **Chapter 3 (`Note Literals and Pitch` & `Scales, Roots, and Modes`):**
    Update the `degree` bullet to explain that `degree` is a signal expression
    (accepting fractional numbers, `&slots`, `~env`/`~adsr`, `~lfo`, `~slide`
    `<`/`>`, and arithmetic, with `.` as a rest; note literals remain
    `pitch`-only), and explain piecewise-linear interpolation between adjacent
    scale notes (within `[-(2^53 - 1), 2^53 - 1]`).
  - **Chapter 4 (`Settings, Variables, and the Builtin Registry`):** Update the
    `degree` table row to `number` and `Modulatable: yes`.
  - **Chapter 5 (`Signal Expressions` & `How Envelopes Extend Voice Lifetime`):**
    Update "three command parameters (`pitch`, `transpose`, `amp`)" to "four
    command parameters (`pitch`, `degree`, `transpose`, `amp`)", remove `degree`
    from the non-modulatable command parameter list, add a `degree` modulation
    example (e.g., `degree=~glide<&melody+~env*2`), and note that envelopes in
    `degree` do not extend voice lifetime on their own.
- **Code comments:** Update the module doc comment in `src/signal_expr.rs`
  (line 3) and the test comment in `src/eval/tests.rs` (line 1047) to include
  `degree`.

---

## 6. Acceptance Criteria & Test Plan

All existing tests (`cargo test`), `cargo fmt --check`, and
`cargo clippy --all-targets -- -D warnings` must pass, plus new tests verifying:

1. **Unit tests in `src/scale.rs`:**
   - `degree_f64_to_midi` matches `degree_to_midi` on positive, zero, and
     negative integers.
   - Fractional interpolation on C major (`024579b`, `root = 60`):
     - `0.5 -> 61.0` (whole-step midpoint `C4`–`D4`)
     - `2.5 -> 64.5` (half-step midpoint `E4`–`F4`)
     - `6.5 -> 71.5` (octave wrap `B4`–`C5`)
     - `-0.5 -> 59.5` (`B3`–`C4`), `-1.5 -> 58.0` (`A3`–`B3`)
     - `-1e-20 -> 60.0` (continuity at zero)
   - 1-note scale (`scale=0`): `0.5 -> root + 6.0`, `-0.25 -> root - 3.0`.
   - Chromatic scale: matches `root + d` for arbitrary fractions.
   - Out-of-range / non-finite: `NaN`, `INFINITY`, `NEG_INFINITY`,
     `MAX_EXACT_INT + 1.0`, `-(MAX_EXACT_INT + 1.0)` all return `None`;
     `MAX_EXACT_INT` and `-MAX_EXACT_INT` return `Some`.
2. **Unit tests in `src/builtin.rs` and `src/params.rs`:**
   - `builtin::is_modulatable("degree")` is `true` and `degree.ty == ValueType::Number`.
   - `parse_tie_expr` parses numeric/slot expressions and rejects `.`.
3. **Evaluator tests in `src/eval/tests.rs`:**
   - **Fractional scalar `degree`:** `degree=0.5` in C major renders
     bit-identically to `pitch=C#4`; `degree=2.5` renders bit-identically to
     `pitch=64.5`; `degree=-0.5` renders bit-identically to `pitch=59.5`.
   - **Tied compound scalar/slot `degree`:** `&0: 02` and `&t: 01` with
     `degree=&0+7 tie=&t` folds to exact MIDI `C5` (`72.0`) -> `E5` (`76.0`)
     (probed via `$pitch | gain level=0.01`).
   - **Arriving & departing slides on `degree`:**
     - Arriving (`<`): `&0: 04`, `&t: 01`, `~glide: slide dur=0.5s:lin`,
       `: degree=~glide<&0 tie=&t | $pitch | gain level=0.01` (at `step=1s` in
       C major): assert exact scaled MIDI `0.60` (`C4`) before the slide,
       `0.64` (`E4`, degree `2.0`—directly verifying degree-space interpolation
       rather than MIDI-space `0.635`) at the slide midpoint, and `0.67` (`G4`)
       at/after arrival.
     - Departing (`>`): same setup with `~glide>&0`, verifying `0.60` before
       the tied onset, `0.64` at the departing slide midpoint, and `0.67` after
       completion.
     - Slide fitting error when the slide duration exceeds the step.
   - **Envelope & LFO modulation on `degree`:**
     - `degree=0+~env*7` (octave sweep in C major) renders finite non-zero audio
       and does **not** extend voice lifetime past `dur` when `amp` has no
       envelope.
     - `degree=&0+(~sq+1)` with a square LFO (probed via `$pitch | gain
       level=0.01`) alternates cleanly between exact diatonic MIDI values
       (`0.60` / `0.64` for `&0=0`, `0.62` / `0.65` for `&0=1`).
     - Compound expression `degree=~glide<&0+~env*2` composes in degree space.
   - **Composition with `transpose`, `mode`, `root`, and `filter track=`:**
     - `degree=0+~env*2 transpose=12` renders bit-identically to
       `degree=7+~env*2` in C major.
     - `degree=0+~env*2` drives `filter track=1` smoothly inside a block.
   - **Rests & tied rests on modulated `degree`:**
     - Untied rest (`degree=.`, `degree=~glide<&0` with `.` in `&0`) produces
       silence.
     - Tied rest (`&0: 0.4`, `&t: 011`, `degree=~glide<&0 tie=&t`, probed via
       `$pitch | gain level=0.01`) holds `0.60` (`C4`) across the rest step
       before gliding to `0.67` (`G4`).
     - Tied rest with envelope (`&0: 0.`, `&t: 01`, `degree=&0+~env*2 tie=&t`)
       holds `&0` while `~env` keeps running.
   - **Natural command length:** slots inside `degree=~glide<&0` count toward
     command `note_count`.
   - **Error cases:**
     - `degree=C4` (note literal) is rejected.
     - `degree=0 pitch=C4` (mutually exclusive) is still rejected.
     - `degree=1/0` is rejected eagerly even on a rest step (`transpose=.`).
     - `degree=1e20` (scalar out-of-range) and `degree=~env*1e20` (dynamic
       out-of-range) fail with the range error.
     - `degree=~env<0` (slide syntax on envelope) and `degree=~glide` (bare
       slide without `<`/`>`) fail cleanly.
4. **CLI end-to-end test in `tests/cli.rs`:**
   - Render a score using `degree=~glide<&melody+~vib*0.1` with `scale=minor`
     and `tie=` to WAV and verify valid duration and non-zero samples.
