# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently
testable phases. Completed phases are never rewritten; progress belongs in
`DIARY.md`, while enduring design decisions belong in `DECISIONS.md`.

## Phase 1 — Logical line continuation

Fold trailing-backslash physical lines into logical lines before statement
parsing, preserving the starting physical line for diagnostics, rejecting a
dangling continuation at end-of-file, and keeping comment-only lines and blank
pattern boundaries intact.

## Phase 2 — Typed durations and curves

Introduce a unit-aware timed expression (`b`/`s`) with typed arithmetic
(duration/number, duration/duration, duration/number), a reusable curve type
with `lin` and the endpoint-safe fixed-`k=5` `exp` ease-out, and
duration-with-curve parsing (`DURATION:CURVE`).

## Phase 3 — Source declarations and namespace

Classify colon definitions into ordinary sequence slots and `adsr`/`slide`
source declarations, keep the source namespace separate from slots and
variables, reject unknown spaced constructors, and parse `~name` source
references including `~s<target`/`~s>target` slide applications and
source-scalar scaling.

## Phase 4 — Envelopes and slides

Implement the generic `Envelope` representation with attack/decay/sustain/
release segments, immediate release from the current value when the gate
interrupts attack or decay, independent per-voice state, and the `slide`
constructor with arriving/departing application.

## Phase 5 — Absolute step and duration

Repurpose `dur` to an absolute lifecycle duration that dynamically defaults to
the per-note `step`, make `step` an absolute per-note onset interval that may be
sequence-backed, compute command logical duration as the sum of step intervals,
and include `step`, `dur`, `tie`, and source target/control dependencies in
command note count.

## Phase 6 — Note events, ties, and rests

Parse `tie` as base-36 truthiness (`.` invalid), resolve notes into tie groups,
reject tied first notes and ties after untied rests, implement tied-rest holding,
final-tied-note release semantics, and source-placement rules.

## Phase 7 — Voices and rendering

Create a phase-zero voice at each untied non-rest onset, update scalar controls
at tied onsets without restarting phase or envelope, render independent
overlapping voices sample by sample, apply amplitude and pitch sources, and
produce abrupt scalar stops or envelope release tails.

## Phase 8 — Pattern tails and fill limits

Separate a pattern's logical duration from its rendered length so release tails
extend the buffer and overlap later patterns, and stop pattern fill at the
logical end rather than the tail end.

## Phase 9 — Modulatable metadata

Mark `pitch` and `amp` modulatable in the builtin registry, coerce sampled
source output to the consuming parameter's type and units, and reject source use
for non-modulatable builtins and source-source arithmetic.

## Phase 10 — Migration and documentation

Migrate every multiplier-style `dur` fixture and example to unit-aware syntax,
add examples and CLI/WAV/regression coverage for the new note timing, update the
README, and run formatting, linting, and the full hardware-independent suite.
