# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently
testable phases. Completed phases are never rewritten; progress belongs in
`DIARY.md`, while enduring design decisions belong in `DECISIONS.md`.

## Phase 1 — Recipe/materialization split

Extract `CommandRecipe` (parsed parameters, resolved slot maps, snapshot
scale/root/mode, step timing) and `CommandValues` (per-note pitch, amp,
boundaries, logical duration) from `prepare_command`, and add
`materialize(note_count)`. `PreparedCommand` pairs a recipe with its natural
values; all existing single-command behavior is unchanged.

## Phase 2 — Pattern fill

Add `fill(pattern_samples)`/`fill_note_count` to the recipe, compute each
pattern's rendered length at commit, cycle every shorter command to that length,
record `rendered_len` on `Pattern`, and size synthesis from it. Overshooting
final notes are clipped by the existing iterator bound.

## Phase 3 — Tests

Add unit tests for a cycled shorter command, a cycled constant command, and
clipped overshoot; update the test that asserted the superseded "shorter command
stops early" behavior; and add a WAV integration test for the motivating score.

## Phase 4 — Documentation

Describe the new rule in `README.md`, including the motivating score as the
`examples/first.ln` example, and record the superseding decision in this folder.

## Phase 5 — Verification

Run formatting, linting, unit and integration tests, and a manual render/watch
smoke check confirming the repeated line stays audible for the whole pattern.
