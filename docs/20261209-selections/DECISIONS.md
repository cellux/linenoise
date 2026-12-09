# Decisions

This file records the durable design decisions that shape implementation across
phases. Decisions remain in force until explicitly superseded; superseded
decisions are retained and linked to their replacements. Progress belongs in
`DIARY.md`, not here.

## D1 — Markers are parser items, and parsing stops at the first `.`

`/` and `.` are recognized in `score::parse` only when the trimmed line is
exactly that one character, before statement parsing. They become explicit
`Item::SelectionStart` / `Item::SelectionEnd` values, so the evaluator never has
to re-inspect source text and no ambiguous line can become both a marker and a
statement. `parse` returns immediately after the first `SelectionEnd`, so
trailing source is neither parsed nor validated, as required.

## D2 — One selection model: a start that defaults to the file beginning

The selection start defaults to the beginning of the file. Every `/` commits the
open pattern and clears the list of collected patterns; every committed pattern
after that point is retained in order. The first `.` commits the open pattern
and stops the score. This single rule covers all cases: no marker is the full
score, a lone `.` selects the prefix, a lone `/` selects the suffix, repeated
`/` moves the goalpost, and `/` immediately before `.` is empty. The evaluator
does not need to know whether a `/` will appear when it first commits a pattern.

## D3 — Evaluate commands eagerly, synthesize lazily

`Evaluator::prepare_command` resolves parameters, slots, scale, root, mode,
tempo, and audio settings into a `PreparedCommand` (per-step pitches, amps,
sample boundaries, and exact logical duration) without generating samples.
Synthesis is a separate, infallible pass over retained patterns. Pre-selection
commands are therefore validated and contribute their state but are never
synthesized, satisfying the "avoid render-and-discard" goal. Derived-pitch
finiteness is checked during preparation so an error before the selection still
fails.

## D4 — Selected audio starts on a fresh logical timeline

`Evaluator::finish` renders only the retained patterns, accumulating
`score_time` from zero and reusing the existing `round(score_time * sr)`
placement and maximum-command-duration pattern length. Mutable score state is
never reset by a marker, so declarations and slots before the selection still
shape it, while discarded pre-selection duration contributes neither rendering
time nor leading silence.

## D5 — Output contracts are unchanged

No CLI or output-path change is introduced. The selected render is the render
handed to `app::run`, so `-o` keeps exact-path atomic replacement and default
invocation keeps the existing playback boundary; empty selections produce the
existing empty render.
