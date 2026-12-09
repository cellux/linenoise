# Variable note durations

## 1. Objective

Add an optional `dur` parameter to the existing `sine` generator. `dur` controls the duration of each note in a command as a multiplier of the command's current `step` duration, while preserving existing behavior when omitted.

The implementation should establish reusable duration-parameter semantics so a future `osc` generator, and potentially effects, can adopt the same model without changing the meaning of durations introduced here.

Existing score syntax, slot semantics, pattern structure, selection markers, synthesis, output behavior, and CLI behavior remain unchanged except where required to support variable note durations.

## 2. User-visible behavior

### `dur` parameter

A `sine` command may contain `dur=EXPRESSION`:

```text
: sine pitch=C4 dur=1
: sine pitch=$p dur=$d/16
```

When `dur` is omitted, its value is `1` for every note, so each note lasts exactly one current `step` and existing scores render identically.

The expression may be a constant or may reference one or more slots. Slot references use the existing expression language and command-prefix resolution. Referenced slot values use the existing base-36 sequence representation; for duration semantics, each base-36 digit maps to its numeric base-36 value (`0` through `z` map to `0` through `35`). Arithmetic is applied per note, so `dur=$d/16` divides every resolved sequence value by `16`.

Existing sequence behavior remains in force:

- A referenced sequence contributes its length when determining the command's note count.
- Shorter sequences cycle by default.
- A trailing `|` makes a sequence non-cycling and holds its final value after exhaustion.
- If several duration-related or other parameter sequences are referenced, the command note count is the maximum referenced sequence length, with one note when no sequence is referenced.
- A duration expression that resolves to a rest is invalid.

Every resolved duration must be finite and strictly greater than zero. Zero and negative durations are rejected as compilation errors, as are rests, non-numeric results, and non-finite results. There is no automatic clipping or normalization of duration values.

### Timing and note boundaries

For note `i`, the logical duration is:

```text
note_duration_i = dur_i * step_seconds
```

where `step_seconds` is the current step duration captured when the command is prepared. `step` continues to support its existing beat- and second-based forms.

Notes begin immediately after the preceding note's duration. A rest consumes its duration and produces silence. Pitch, amplitude, and other per-note values advance at the same note index, and pitch changes occur at the resulting cumulative boundaries.

Boundaries are computed from cumulative logical time with absolute rounding:

```text
boundary_0 = round(0 * sample_rate)
boundary_i = round((dur_0 + ... + dur_(i-1)) * step_seconds * sample_rate)
boundary_n = round((dur_0 + ... + dur_(n-1)) * step_seconds * sample_rate)
```

The implementation must not repeatedly round individual note durations and add those rounded counts, avoiding cumulative rounding drift.

A duration must be strictly positive in logical time, but it may still produce an interval of zero samples after rounding. Such a note consumes its sequence position and logical duration, produces no samples, and does not advance oscillator phase because there are no samples to process. This is permitted and keeps the rule independent of sample rate. If all intervals render to zero samples, the command may have a positive logical duration while contributing an empty buffer; subsequent patterns still begin according to the cumulative logical timeline.

The command's logical duration is the exact sum of its note durations multiplied by `step_seconds`. Its rendered sample length is the final absolute rounded boundary. Boundary calculations must be checked for finite, non-negative, representable sample indices before conversion to `usize`, and failures must be reported rather than silently overflowing. Existing oscillator phase continuity, sample-start timing, rest behavior, amplitude handling, mix validation, and MIDI/frequency conversion remain unchanged within each variable-length note.

### Patterns, selections, and output

A pattern's logical duration remains the maximum logical duration of its concurrent commands. Commands in one pattern still start together at pattern-local time zero; shorter commands finish earlier while longer commands continue. Sequential pattern placement continues to use the cumulative logical-time grid and absolute score-time rounding.

Selection markers (`/` and `.`) retain their current semantics. Variable-duration commands inside selected intervals are evaluated and rendered using the same rules as ordinary commands; discarded pre-selection audio is not synthesized.

WAV output, playback, atomic replacement, channel handling, range validation, and CLI behavior remain unchanged.

## 3. Proposed architecture

### Reusable duration parameter representation

Extend the parameter model with a reusable numeric per-note duration expression representation rather than hard-coding duration logic in the `sine` branch. It should support constants and expressions containing slot references, resolve slots using the command prefix, and distinguish invalid rests from numeric values.

Initially accept `dur` only for `sine`, but validate and evaluate it through the reusable representation. Future generators can opt into the same parameter without changing the expression or sequence semantics.

The duration slot sequence should use the numeric base-36 mapping already used by pitch-like numeric sequences, but unlike pitch/degree/transpose it must not permit `.` as a valid value. A slot containing `.` should be diagnosed when used for `dur`; the implementation may represent it as a rest during generic sequence parsing and reject it during duration validation, or introduce a dedicated duration sequence kind that rejects it directly. The trailing `|` modifier remains supported.

### Command preparation

In `eval::prepare_command`:

1. Parse `dur` at most once, alongside the existing `pitch`, `degree`, `transpose`, and `amp` parameters.
2. Reject `dur` on commands other than `sine` with the existing unknown/unsupported-parameter diagnostic model.
3. Default to the constant expression `1.0` when omitted.
4. Collect duration slot references and resolve them with the command prefix using a duration-specific or reusable numeric `SeqKind`.
5. Include the maximum duration-sequence length in command note-count calculation.
6. Evaluate duration, pitch, transpose, and amplitude values for every note index using existing cycling/holding behavior.
7. Reject duration rests and any value that is not finite and strictly positive, with the source line attached.
8. Compute cumulative note boundaries from exact duration values, `step_seconds`, and the fixed sample rate using absolute rounding.
9. Store per-note duration-independent render data, boundaries, and the exact summed logical duration in `PreparedCommand`.

The prepared command should continue to capture all mutable score state needed for deferred selection rendering. Later setting or slot changes must not affect an already prepared command.

### Synthesis

Update `PreparedCommand` so its boundaries represent the variable note intervals. `synthesize_command` should already iterate over each note's `[boundary_i, boundary_(i+1))` interval; preserve this structure and ensure the existing phase advancement applies for both pitched notes and rests over the variable interval length.

No duration-specific synthesis logic should be needed beyond using the prepared boundaries. A note with a rest pitch contributes silence while consuming its full interval and advances phase according to the existing rest rule when a prior frequency exists.

Pattern synthesis should continue to size its local buffer from the longest prepared command's rendered boundary and to advance pattern logical time from the maximum exact command logical duration. Score placement and selection rendering should remain unchanged apart from receiving the new command durations.

### Compatibility and diagnostics

Keep the current parameter parser's duplicate-parameter and unknown-parameter checks. `dur` is a recognized reusable parameter but is initially legal only on `sine`. Preserve line-numbered errors for malformed expressions, undefined or invalid slots, rests, non-finite values, and non-positive durations.

Do not change the meaning of existing slot kinds, `step`, pattern boundaries, selection markers, playback, WAV output, or atomic output behavior.

## 4. Testing strategy

### Parameter and sequence tests

Add tests for:

- omitted `dur` producing byte/sample-equivalent timing to the existing one-step-per-note behavior;
- constant durations such as `dur=2` and rational/expression values such as `dur=1/16`;
- base-36 duration slots (`d: 123`, `d: a`) and per-note arithmetic (`dur=$d/16`);
- command-prefix resolution for duration slots;
- duration sequences contributing to command note count;
- interaction with longer pitch, degree, transpose, and amplitude sequences;
- default cycling and trailing `|` holding behavior;
- duplicate `dur` parameters;
- unknown or unsupported use of `dur` on non-`sine` commands;
- undefined slots, malformed expressions, and invalid slot characters;
- rejection of zero, negative, non-finite, and rest-valued durations;
- rejection with the correct source line and a useful diagnostic.

### Timing and synthesis tests

Add low-sample-rate evaluator tests that verify:

- note boundaries are based on cumulative durations with absolute rounding;
- independently rounding each note would produce a different result in a fractional-duration case, and the implementation follows cumulative rounding;
- strictly positive durations that round to zero samples consume a note position but emit no samples, while still advancing logical command/pattern time;
- `dur=1` preserves existing fixed-step boundaries;
- pitch and amplitude changes occur at the variable note boundaries;
- rests consume their duration and produce silence;
- oscillator phase remains continuous across variable-duration pitch changes and rests;
- command logical duration equals the exact sum of its note durations;
- a constant duration with an N-value pitch sequence produces N notes;
- a duration sequence longer than another parameter sequence determines the note count, with other sequences cycling or holding as before.

### Pattern, selection, and regression tests

Add tests that verify:

- concurrent commands in one pattern retain their own variable durations;
- a pattern's logical duration is the maximum of its commands' summed durations;
- sequential patterns start from cumulative logical time using the existing score-level rounding model;
- selected variable-duration audio starts at time zero and discarded pre-selection audio is not synthesized;
- existing full-score behavior is unchanged when `dur` is absent;
- existing scale, pitch, amp, WAV, playback-dispatch, atomic-output, and range-validation tests remain green.

Keep normal tests hardware-independent. Actual playback remains manual or opt-in as in previous milestones.

## 5. Implementation sequence

1. Add a reusable numeric duration parameter/sequence representation and unit tests for base-36 mapping, expressions, cycling, holding, and invalid values.
2. Extend command preparation to parse `dur`, enforce `sine`-only support, resolve duration slots, include their lengths in note-count calculation, and validate positive finite values.
3. Replace fixed step boundaries with cumulative duration boundaries and compute exact summed command logical duration.
4. Preserve and test synthesis behavior for variable intervals, rests, phase continuity, pitch/amp changes, and fixed-step compatibility.
5. Verify pattern placement and selection rendering with variable command durations, including maximum-duration pattern scheduling.
6. Update README documentation and examples with `dur`, base-36 duration slots, expression arithmetic, validation rules, and timing examples.
7. Run formatting, linting, unit tests, integration/CLI tests, and explicit WAV smoke tests.

## 6. Completion criteria

The change is complete when:

- `sine` accepts optional `dur` expressions and defaults to the current one-step behavior.
- Duration slot values use base-36 numeric values, support command-prefix resolution, cycling, holding with `|`, and arithmetic expressions such as `dur=$d/16`.
- Every note duration is a strictly positive finite multiplier of the command's current `step`.
- Note boundaries use cumulative logical durations with absolute sample rounding; positive durations that round to zero samples are allowed and consume logical time without emitting samples.
- Boundary/sample-index overflow is detected and reported rather than silently converted.
- Duration sequences participate in command note-count determination under existing sequence rules.
- Rests consume their specified duration, and pitch/amp/phase behavior remains correct across variable intervals.
- Pattern logical duration remains the maximum exact duration of its concurrent commands, and selection/pattern placement semantics remain intact.
- Existing scores without `dur` retain their prior timing and output behavior.
- Errors are line-numbered and destination/output behavior remains unchanged.
- Automated tests, formatting, linting, and documentation are complete, with no normal test requiring audio hardware.
