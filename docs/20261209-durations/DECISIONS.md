# Decisions

This file records the durable design decisions that shape implementation across
phases. Decisions remain in force until explicitly superseded; superseded
decisions are retained and linked to their replacements. Progress belongs in
`DIARY.md`, not here.

## D1 — A dedicated `SeqKind::Duration` rejects rests directly

Duration slots share the numeric base-36 mapping used by pitch-like sequences
(`0`..`z` map to `0`..`35`), but `.` is rejected while parsing the sequence
rather than being represented as a rest and rejected later. A duration is never
a rest, so failing at the point of interpretation gives the most direct
diagnostic and keeps the rest/propagation machinery out of the duration path. A
slot may still be read with different kinds by different parameters, so the same
slot value can be a rest for `pitch` and an error for `dur`.

## D2 — `DurationSpec` is the reusable per-note representation

`params::DurationSpec` wraps a constant or slot-referencing expression and
resolves slot references with the command prefix. Its `eval` returns a numeric
value or a line-numbered error, so future generators and effects can adopt the
same semantics without reimplementing validation. The command layer still owns
the strictly-positive and finite check, because it is a property of the resolved
per-note value, not of the expression shape.

## D3 — Boundaries use cumulative rounding, and zero-sample notes are legal

Note boundaries are `round((dur_0 + ... + dur_(i-1)) * samples_per_step)`,
computed once per boundary from a running cumulative duration. Rounding each
note length and adding the rounded counts is deliberately avoided, so fractional
durations cannot accumulate drift. Reusing `samples_per_step` with an exact
integer cumulative duration makes `dur=1` bit-identical to the previous fixed
grid. A strictly positive duration may still round to a zero-sample interval;
that note consumes its sequence position and logical time but emits no samples
and does not advance oscillator phase.

## D4 — Sample indices are checked, never silently saturated

`to_sample_index` verifies that a boundary is finite, non-negative, and below
`usize::MAX` before conversion, so an overflowing score fails compilation
instead of relying on Rust's saturating `as usize` cast. The command's logical
duration remains the exact sum of its note durations times the captured
`step_seconds`, independent of the rounded rendered length.

## D5 — `dur` is recognized generically but legal only on `sine`

The parameter parser knows `dur` as a first-class parameter (duplicate detection
included) and preparation rejects it on any other command with an
unsupported-parameter diagnostic. This is the extension point future generators
opt into; no expression, sequence, or timing semantics change when they do.

## D6 — Existing duration and placement contracts are unchanged

Pattern logical duration remains the maximum exact logical duration of its
concurrent commands, sequential patterns still begin at the cumulative
`round(score_time_seconds * sr)` grid, and selections still render retained
patterns from time zero. WAV output, playback, atomic replacement, channel
handling, range validation, and CLI behavior are untouched.
