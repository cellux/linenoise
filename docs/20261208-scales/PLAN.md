# Scales and scale-degree pitch selection

## 1. Objective

Extend the score language so pitches can be expressed as scale degrees in addition to the existing absolute/semitone-offset `pitch` parameter. Add mutable score-level `scale` and `root` settings and an optional `transpose` parameter for semitone shifts.

The existing parser, expression language, slot behavior, rendering model, timing, WAV output, playback behavior, and validation rules remain unchanged except where required to support scale-degree pitch calculation.

## 2. User-visible behavior

### Score-level settings

Add three settings that behave like `bpm` and `step`: they may be defined or redefined at any point in the score, and a change affects only subsequent commands.

```text
scale=major root=C4 mode=1
```

Defaults from the beginning of every score are:

- `scale=major`
- `root=C4`
- `mode=0`

`root` is the absolute MIDI pitch of scale degree `0`. It accepts the same absolute note-base syntax as a pitch base:

- note names such as `C4`, `C#4`, and `Db3`
- the `C-4` spelling for `C4`
- an unsigned MIDI note number such as `60`

Root values are absolute bases; root expressions and semitone suffixes are not needed.

### Named and custom scales

Named scales are matched case-sensitively. The initial named set and aliases are:

| Canonical name | Semitone offsets | Alias |
|---|---:|---|
| `major` | `024579b` | `M` |
| `minor` (natural minor) | `023578a` | `m` |
| `harmonic-minor` | `023578b` | `hm` |
| `melodic-minor` | `023579b` | `mm` |
| `major-pentatonic` | `02479` | `Mp` |
| `minor-pentatonic` | `0357a` | `mp` |
| `blues` | `03478a` | `b` |
| `chromatic` | `0123456789ab` | `c` |
| `whole-tone` | `02468a` | `wt` |
| `diminished` | `0235689b` | `dim` |

A custom scale uses the compact form shown by the semitone-offset column, for example:

```text
scale=024579b
```

Custom scales must:

- begin with `0`
- contain only lowercase base-36 digits `0` through `b`
- contain strictly increasing semitone offsets
- remain within one octave (`0` through `b`)
- contain at least one note; `scale=0` is valid

Unknown names, malformed custom scales, duplicate or decreasing offsets, and offsets outside `0`–`b` are errors.

### Scale modes

``mode` is a finite integer-valued score setting, so expressions such as `mode=1+1` are accepted but slot references and fractional results are rejected. Because numeric expressions use `f64`, mode values must also be within the exactly representable integer range `[-(2^53-1), 2^53-1]`. Values may be negative or large within that range and wrap by the number of notes in the configured scale. `mode=0` selects the original scale pattern.

Modes rotate the scale’s cyclic step intervals and rebase the resulting offsets at zero. They do not simply rotate the absolute offset list: this preserves the invariant that degree `0` is always the configured root. For example, with `scale=major`:

```text
mode=0  -> 024579b  // Ionian
mode=1  -> 023579a  // Dorian
mode=2  -> 013578a  // Phrygian
```

The configured `root` remains the tonic for every mode. To change the tonic, change `root`. A one-note scale is unaffected by its mode.

### `sine` pitch parameters

The existing `pitch` parameter remains supported. Add `degree` and `transpose`:

```text
: sine pitch=C4+$0 transpose=-12
: sine degree=$0 transpose=0.5
: sine degree=0 amp=0.5
```

`pitch` and `degree` are mutually exclusive. Supplying both is an error. If neither is supplied, the command retains the existing implicit `pitch=A4` behavior.

`transpose` is optional, defaults to `0`, and may accompany any of the three pitch-selection cases: explicit `pitch`, `degree`, or neither. It is a numeric semitone offset and may be fractional. It accepts the existing numeric expression and slot-reference syntax and is evaluated independently for every step. If it resolves to a rest, that step is a rest, with the same propagation behavior as other pitch expressions.

`pitch` keeps its existing semantics, including note/MIDI bases, semitone offset expressions, slot sequences, and rests. `transpose` is added to the resulting MIDI value before final MIDI-range clamping and frequency conversion.

`degree` accepts numeric expressions and slot references, is evaluated per step, and must produce finite integer-valued results within the exactly representable `f64` integer range `[-(2^53-1), 2^53-1]`. Negative and large degrees are allowed within that range. A direct `degree=.` is a rest, and a slot reference or expression that resolves to a rest propagates the rest as it does for existing pitch expressions. The active mode affects only degree-based pitch calculation; explicit `pitch` commands are unaffected by `mode`.

For an integer degree `d`, a scale containing `n` offsets, and the selected scale offset at index `i`, calculate:

```text
 octave = floor_div(d, n)
 index  = euclidean_remainder(d, n)
 midi   = root_midi + 12 * octave + scale_offsets[index] + transpose
```

Thus `degree=0` is the root, `degree=n` is the root one octave above, and `degree=-1` is the final scale note below the root before final MIDI-range clamping. The final computed MIDI value is clamped to `0..127`; the root setting itself is not range-clamped. A degree rest contributes silence while preserving the existing oscillator phase-continuity behavior.

Scale and root are captured when each command is rendered. Later changes do not modify already-rendered commands. The score’s `bits` setting remains relevant only to output encoding, not pitch calculation.

## 3. Existing behavior to preserve

- Existing absolute `pitch` syntax and default `A4` behavior.
- Existing expression grammar, per-step slot resolution, cycling/holding rules, and rest propagation.
- Existing command duration calculation from the longest referenced slot sequence.
- Existing sine phase continuity, sample-start timing, frequency conversion, mixing, range validation, and output paths.
- Existing score processing from top to bottom.
- Existing restrictions and diagnostics for `sr`, `ch`, and `bits`.
- Existing playback and WAV behavior.

## 4. Proposed architecture

### Score settings and state

Extend the evaluator’s mutable timing/pitch environment with:

- a parsed base scale representation containing ordered semitone offsets
- a root MIDI value, without independently clamping it to the MIDI range
- a finite integer mode value

Initialize these to the major scale, MIDI `60` (`C4`), and mode `0`. Add `scale`, `root`, and `mode` cases to settings evaluation. Unlike `sr`, `ch`, and `bits`, they are not top-level-only or single-declaration settings. Validate `mode` as a finite integer-valued numeric expression, but retain its unbounded signed value until effective-scale calculation.

Keep scale parsing separate from rendering. A scale parser should resolve canonical names and exact aliases, then validate custom offset strings and return a reusable validated representation. A root parser should reuse the existing note/MIDI parsing logic while requiring a complete absolute base.

### Parameter parsing

Extend parameter-specific parsing with a degree representation and a transpose expression. Reuse the existing expression AST for numeric per-step evaluation. Degree and transpose slot references should be collected and resolved using the command prefix exactly as existing `pitch` and `amp` references are resolved.

The evaluator should parse command parameters once, reject duplicate parameters and the simultaneous presence of `pitch` and `degree`, then determine the command length from all referenced pitch, degree, transpose, and amplitude sequences. Slot-free parameters remain one-step constants.

Degree slot content should use the existing pitch-like sequence interpretation: base-36 characters represent per-step numeric values and `.` represents a rest. Expressions propagate rests. After evaluating each degree step, reject non-finite or non-integral values before applying scale wrapping.

### Rendering

At command-render time, snapshot the current scale, root, and mode. Derive the effective mode-specific scale once for the command by rotating the base scale’s cyclic step intervals and rebasing the offsets at zero. Resolve the selected pitch source per step:

1. explicit `pitch`: evaluate its existing MIDI base/offset, then add the evaluated transpose;
2. explicit `degree`: evaluate the integer degree, map it through the current root and effective mode-specific scale with Euclidean wrapping, then add transpose;
3. neither: use MIDI `69` (`A4`), then add transpose.

For every non-rest result, require the computed MIDI value to be finite, then clamp it to `0..127` before converting it to frequency. Preserve the existing rest and phase logic. Transpose must preserve rest propagation rather than altering a rest into a note. Convert the clamped MIDI value to frequency using the existing `midi_to_freq` function and retain the current finite-frequency checks.

## 5. Testing strategy

### Settings and scale parsing

Add tests for:

- default major scale and `C4` root
- each canonical named scale and exact alias
- case-sensitive distinction between `M` and `m`
- unknown names and invalid custom values
- custom scales beginning at zero, including `scale=0`
- rejection of uppercase custom digits, separators, missing zero, duplicate/decreasing offsets, and offsets above `b`
- root note names, accidentals, `C-4`, MIDI roots, and invalid root syntax
- scale/root/mode changes affecting only later commands
- mode affecting degree-based pitches but not explicit pitch-based commands

### Degree and transpose parsing/evaluation

Add tests for:

- `degree=0` resolving to the root
- positive octave wrapping and negative-degree wrapping
- scale offsets for major, minor, and custom scales
- mode interval rotation and rebasing for named and custom scales, including mode wrapping and the single-note case
- integer validation and exactly-representable-range checks for degree expressions, including large positive and negative values
- integer validation, exactly-representable-range checks, and wrapping for the global `mode` setting
- degree expressions and prefix-resolved slot references
- degree rests and rest propagation through expressions
- mutual exclusion of `pitch` and `degree`
- implicit `A4` when neither is supplied
- transpose with explicit pitch, degree, and implicit A4
- transpose rest propagation
- final MIDI clamping for low, high, and fractional values, while root values themselves are not independently clamped
- fractional transpose values and per-step transpose sequences
- transpose slot cycling/holding and command-length participation
- duplicate and unknown parameters

Tests should compare rendered sample/frequency behavior at low sample rates where practical, and may test the computed MIDI values through a focused helper to avoid relying on fragile waveform byte comparisons.

### Regression and integration coverage

Run the existing parser, evaluator, renderer, WAV, playback, and CLI tests unchanged except where new syntax requires additions. Add score examples demonstrating named scales, custom scales, degree sequences, root changes, and transpose. Update the README with the new settings, scale table, parameter rules, wrapping examples, and error constraints.

## 6. Implementation sequence

1. Add validated scale data structures, named scales, aliases, and custom-scale parsing with unit tests.
2. Add root parsing and mutable default/current scale, root, and mode state to the evaluator.
3. Extend command parameter parsing and slot-sequence kinds for degree and transpose.
4. Implement mode interval rotation/rebasing, degree-to-MIDI conversion, Euclidean octave wrapping, integer validation, and mutual-exclusion rules.
5. Integrate transpose with explicit pitch, degree pitch, and implicit A4 rendering while preserving rests and phase behavior.
6. Add focused evaluator and regression tests for timing, sequence length, wrapping, rests, and fractional transposition.
7. Update README and examples.
8. Run formatting, linting, unit tests, integration tests, and the complete existing regression suite.

## 7. Completion criteria

The change is complete when:

- `scale`, `root`, and `mode` work as mutable score-level settings with the specified defaults and timing semantics.
- All canonical scales and aliases resolve case-sensitively, and validated custom scales are accepted.
- `sine degree=...` maps integer degrees to the configured scale, root, and mode with correct positive and negative octave wrapping.
- `pitch` and `degree` cannot appear together, and `mode` does not alter explicit `pitch` commands.
- `transpose` supports fractional per-step semitone offsets with either pitch source or the implicit A4.
- Degree rests preserve existing oscillator rest and phase semantics.
- Existing pitch, amp, render, WAV, playback, CLI, and atomic-output behavior remains intact.
- Automated tests cover the new functionality without requiring audio hardware, and formatting/linting/tests pass.
