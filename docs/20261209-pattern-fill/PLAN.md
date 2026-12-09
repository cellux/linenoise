# Pattern fill for commands shorter than their pattern

## 1. Objective

Change concurrent-pattern semantics so a command whose natural length is
shorter than its pattern does not simply stop early, but cycles its sequences
(slot values, expressions, and `dur`) to fill the pattern's duration. This lets
a short bass or pedal line repeat underneath a longer lead line instead of
dropping out. The pattern's duration, placement, selections, diagnostics, WAV
output, playback, and watch mode are otherwise unchanged.

## 2. Motivation

The current rule (from the initial-version and durations plans) is that a
command's duration is the longest slot-backed sequence it references, and that
shorter commands "finish earlier while longer commands continue". A composer
writing:

```text
0: 450.452.451.450.
1: 02
: sine pitch=C4+$0 dur=1/2 amp=0.1
: sine pitch=C3+$1 amp=0.4
```

expects the two-note pedal to repeat under the sixteen half-step upper line,
but the pedal ends after one second. Cycling the shorter command is the natural
tracker-style behavior.

## 3. User-visible behavior

- A command's *natural* length is unchanged: one note per step of its longest
  referenced slot-backed sequence, or one note when it references no slots.
- A pattern's logical duration and rendered length remain the maximum natural
  logical duration and maximum natural final sample boundary of its commands.
- Every command shorter than the pattern is materialized for enough notes to
  reach the pattern's rendered length, cycling each of its sequences from the
  start. A constant command therefore repeats one note per `dur`.
- If the final cycled note would extend past the pattern end, it is clipped at
  the pattern boundary. Clipping shortens samples only; it never lengthens the
  pattern, and it does not error.
- Rests, phase continuity, cumulative absolute rounding, range validation,
  selections, sequential placement, and fault diagnostics are unchanged.

## 4. Proposed architecture

Split command preparation into a reusable recipe and per-note materialization:

- `CommandRecipe` holds the parsed parameters, resolved slot maps, snapshot
  scale/root/mode, captured step seconds, and `samples_per_step`.
- `CommandValues` holds materialized per-note pitch, amp, cumulative boundaries,
  and exact logical duration.
- `PreparedCommand` pairs a recipe with its natural values.
- `CommandRecipe::materialize(n)` evaluates the recipe for any note count;
  `fill(pattern_samples)` finds the smallest `n` whose final boundary reaches
  the pattern length and materializes it.
- `commit_pattern` computes the pattern's rendered length from the natural
  values, fills every shorter command, and records the rendered length on the
  `Pattern`.
- `synthesize_pattern` sizes its buffer from the pattern's recorded rendered
  length and clips note ends there.

Filling happens at commit time, which includes patterns that a later `/`
discards, so pre-selection validation is preserved.

## 5. Testing strategy

- Unit tests: a shorter command cycles to fill (including a constant command),
  an overshooting cycle is clipped without lengthening the pattern, and the
  motivating half-step/pedal score keeps its pedal audible after the first
  second.
- Regression: existing concurrency, variable-duration, placement, selection,
  zero-sample-note, and range tests remain green apart from the one test that
  asserted the superseded "shorter command stops early" behavior.
- Integration: a WAV test renders the motivating score and checks its 4-second
  length and sustained peak.

## 6. Completion criteria

- A shorter command in any pattern fills that pattern's duration; an
  overshooting final note is clipped with no sample beyond the pattern end.
- Pattern duration, sequential placement, selections, diagnostics, WAV output,
  playback, and watch mode are unchanged.
- Formatting, linting, unit, integration, and manual checks pass.
