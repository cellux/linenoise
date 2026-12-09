# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently
testable phases. Completed phases are never rewritten; progress belongs in
`DIARY.md`, while enduring design decisions belong in `DECISIONS.md`.

## Phase 1 — Reusable duration representation

Add a `SeqKind::Duration` slot interpretation that uses the numeric base-36
mapping and rejects `.`, and a reusable `DurationSpec` (constant or expression,
slot references resolved with the command prefix) whose evaluation rejects rests
and reports a numeric value. Unit-test base-36 mapping, cycling, holding, rest
rejection, and expression arithmetic.

## Phase 2 — Command preparation

Parse an optional `dur` at most once alongside `pitch`, `degree`, `transpose`,
and `amp`; reject it on non-`sine` commands; default it to the constant `1`;
resolve its slots with the command prefix; include the maximum duration-sequence
length in the command note count; and reject every non-finite or non-positive
duration with the source line attached.

Tests: constant/rational durations, base-36 duration slots, prefix resolution,
note-count contribution, interaction with every other sequence, cycling/holding,
duplicate/unknown/undefined/malformed/rest/invalid values.

## Phase 3 — Cumulative boundaries

Replace the fixed `step * samples_per_step` boundaries with rounded cumulative
duration boundaries, compute the exact summed logical duration, and check each
sample index for finiteness, non-negativity, and representability before
converting to `usize`.

Tests: cumulative (not per-note) rounding, zero-sample notes that still consume
logical time, `dur=1` compatibility, boundary overflow.

## Phase 4 — Synthesis for variable intervals

Keep `synthesize_command` iterating over each note's `[boundary_i,
boundary_(i+1))` interval, preserving phase continuity across variable-length
pitched notes and rests.

Tests: variable notes equal expanded fixed steps, amp/pitch changes at the new
boundaries, rests consuming their duration, phase continuity, exact command
duration.

## Phase 5 — Patterns, selections, and output

Confirm concurrent commands keep their own durations, a pattern's logical
duration is the maximum of its commands' durations, sequential placement uses
cumulative logical time, and selections render variable-duration commands on a
fresh timeline. Add `tests/cli.rs` WAV coverage and an example.

## Phase 6 — Documentation and verification

Document `dur`, base-36 duration slots, expression arithmetic, validation rules,
and cumulative timing in `README.md`; add `examples/durations.ln`; run
formatting, linting, unit, integration, and explicit WAV smoke tests.
