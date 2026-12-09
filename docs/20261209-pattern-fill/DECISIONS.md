# Decisions

This file records the durable design decisions that shape implementation across
phases. Decisions remain in force until explicitly superseded; superseded
decisions are retained and linked to their replacements. Progress belongs in
`DIARY.md`, not here.

## D1 — Shorter commands fill their pattern by cycling (supersedes "shorter commands finish earlier")

A command shorter than its pattern no longer stops early. It cycles its slot
values, expressions, and `dur` from the start until it reaches the pattern's
duration, so a repeated pedal or backing line stays audible under a longer lead.
This supersedes the initial-version/durations statement that "shorter commands
finish earlier while longer commands continue"
(`docs/20261209-durations/PLAN.md`, section on pattern duration). A constant
command repeats one note per `dur`, which at the default duration is a
continuous tone because sine phase is continuous.

## D2 — The pattern's duration and rendered length are unchanged

The pattern's logical duration remains the maximum *natural* logical duration of
its commands, and its rendered length remains the maximum *natural* final sample
boundary. Filling never lengthens a pattern.

## D3 — An overshooting final note is clipped at the pattern boundary

Filling stops as soon as the final boundary reaches the pattern's rendered
length; the last note may therefore cross the end. Synthesis clips note ends at
the buffer length, so the render never contains samples beyond the pattern
boundary. Clipping is silent and is not an error; note durations themselves are
never modified.

## D4 — Commands are split into a recipe and materialized values

`CommandRecipe` retains the parsed and slot-resolved inputs and captured step
timing; `CommandValues` holds the per-note result. `materialize(n)` produces
values for any note count, and `fill(pattern_samples)` chooses the note count
that reaches the pattern length. `PreparedCommand` pairs a recipe with its
natural values. Filling happens in `commit_pattern`, including for patterns a
later `/` discards, which preserves the existing pre-selection validation.

## D5 — Placement, selections, and diagnostics are untouched

Sequential placement still uses the pattern's exact natural logical duration and
absolute `round(score_time_seconds * sr)` starts. Selection rendering still
starts retained patterns at time zero. Range validation, rest handling, phase
continuity, cumulative rounding, WAV output, playback, and watch mode are
unchanged.
