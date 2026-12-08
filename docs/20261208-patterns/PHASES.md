# Phases

This file converts `PLAN.md` into ordered, independently testable implementation phases. Completed phases are not rewritten; progress is in `DIARY.md`, while enduring design choices are in `DECISIONS.md`.

## Phase 1 — Boundary-preserving parser representation

Change `score::parse` to return an ordered item stream that retains blank and whitespace-only lines as explicit separators while ignoring comment-only lines, and collapse runs of blank lines to one separator. Preserve source line numbers on every statement. Unit-test separator retention, whitespace-only separators, comment-only lines not separating, consecutive-blank collapsing, and leading/trailing blanks.

## Phase 2 — Structural state machine

Add evaluator state for an open pattern distinct from the committed/no-pattern region. A command opens and joins a pattern; a separator commits the open pattern and is a no-op when none is open; settings and slot definitions execute only while no pattern is open and otherwise report the offending source line. Keep `seen_music` enforcing the existing top-level-only `sr`, `ch`, and `bits` rules.

## Phase 3 — Pattern-local buffer and logical duration

Add a pattern-local sample buffer plus an explicit logical-duration field to the evaluator. Refactor command rendering to mix into the local buffer at local time zero and to record the maximum command logical duration (`command_len * step_seconds`), keeping per-command phase, absolute rounded step boundaries, and per-command global-state snapshots intact.

## Phase 4 — Commit and score-cursor placement

Implement pattern commit: mix the rendered local buffer into the score mix at `round(score_time_seconds * sr)`, grow the score mix for any rendered tail, advance `score_time_seconds` by the exact logical duration, and clear the pattern. Commit the final open pattern in `finish` before validating the complete mix.

## Phase 5 — Global settings and slots across patterns

Verify and cover that settings and slot definitions persist as score-global state across committed patterns, that redefinitions affect only later patterns, that mutable scale/root/mode/bpm/step changes between patterns leave earlier audio untouched, and that inside-pattern declarations fail with line diagnostics.

## Phase 6 — Evaluator, integration, and example tests

Add focused evaluator tests for concurrency within a pattern, sequential concatenation, the cumulative logical-time grid, maximum-command-duration patterns, slot persistence and redefinition, settings between patterns, structural errors, harmless blanks, post-placement range validation, and empty/global-only scores. Update the tests whose old assumption was one shared global buffer, add end-to-end WAV coverage for sequential patterns, and keep existing parser, timing, WAV, playback, and CLI tests green.

## Phase 7 — Documentation and examples

Document blank-line separators, global declaration placement, concurrency within patterns, and logical duration in the README; add `examples/patterns.ln` and refresh the `examples/scales.ln` header for sequential patterns.

## Phase 8 — Verification

Run `cargo fmt --check`, `cargo clippy --all-targets`, and the unit, integration, and CLI test suites, and render the examples to WAV as a hardware-independent smoke check.
