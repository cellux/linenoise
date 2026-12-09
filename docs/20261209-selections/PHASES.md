# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently
testable phases. Completed phases are never rewritten; progress belongs in
`DIARY.md`, while enduring design decisions belong in `DECISIONS.md`.

## Phase 1 — Boundary-aware parsing

Add standalone `/` (`SelectionStart`) and `.` (`SelectionEnd`) items to the
score item stream. Recognize them only when the trimmed line is exactly one
marker, leave them out of the command/comment grammar, and stop parsing at the
first end marker so trailing source is never validated.

Tests: exact marker recognition with whitespace, comments not being markers,
markers with extra tokens staying in the ordinary grammar, stop-at-ending.

## Phase 2 — Selection state machine

Teach the evaluator the marker transitions: commit the open pattern, clear the
collected patterns on `/`, and finalize on `.`. Cover the no-marker, prefix
(`.` only), suffix (`/` only), repeated `/`, and empty-interval cases.

Tests: committed boundary behavior, moving goalposts, prefix/suffix selection,
empty selections, errors before/inside the interval.

## Phase 3 — Deferred evaluation

Split command evaluation from synthesis so pre-selection commands are validated
and capture the mutable score state but never produce samples. Retain committed
patterns as an ordered intermediate representation.

Tests: pre-selection state (root, slots, settings) still shapes selected audio;
errors before the selection still fail; selected render equals the equivalent
marker-free score.

## Phase 4 — Selected rendering

Place only the retained patterns on a fresh logical timeline starting at time
zero, reusing the existing cumulative placement and rounding model, then run the
existing mix range validation.

Tests: discarded duration adds no leading silence, sequential placement is
preserved, concurrent commands stay concurrent, declaration-only selections are
empty, range validation still fires.

## Phase 5 — Output integration

Flow the selected render through `app::run` unchanged for both `-o` WAV output
and hardware-independent playback, keeping atomic replacement and failure
behavior.

Tests: selected WAV is byte-identical to the selected-only score, prefix
selection in WAV, failed selection leaves the destination untouched, playback
receives only the selected render.

## Phase 6 — Documentation and examples

Document marker syntax, placement rules, selection timing, and parse-stop
behavior in `README.md`, and add `examples/selection.ln`.
