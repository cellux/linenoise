# Decisions

This file records the durable design decisions that shape implementation across milestones. Decisions remain in force until explicitly superseded; superseded decisions are retained and linked to their replacements. Work progress belongs in `DIARY.md`, not here.

Numbering continues from the scales milestone. D4 (rest/phase continuity), D5 (sample-start timing), D6 (command length), D7 (pitch base parsing), D8 (parameter-specific slot semantics), D23 (scale representation), D25 (mutable scale/root/mode), and D28-D32 remain in force; this milestone extends them.

## D33 — Blank-line boundaries are first-class parse items

`score::parse` returns `Vec<Item>` instead of `Vec<Statement>`. `Item::Separator` marks a blank or whitespace-only line; `Item::Statement` wraps settings, slot definitions, and commands. Comment-only lines emit no item and never separate patterns. Runs of blank lines collapse to one separator, so the parser representation already guarantees that repeated separators cannot create empty patterns or advance time. Statement line numbers are unchanged.

## D34 — Structural pattern state lives in the evaluator

The evaluator owns the pattern state machine rather than the parser. It distinguishes no-open-pattern from an open pattern: a command opens and joins the open pattern, a separator commits it, and settings and slot definitions execute only while no pattern is open. A declaration inside an open pattern is an error at that declaration's line. Committing an already-committed/no pattern is a no-op, so leading, trailing, and consecutive separators add no time. `seen_music` (set by the first slot definition or command) continues to enforce that `sr`, `ch`, and `bits` are declared before music, once, and therefore the sample rate is fixed before the first pattern.

## D35 — The pattern buffer is separate from the score mix

Command rendering targets a pattern-local `Vec<f64>` rendered from local time zero. The evaluator additionally tracks `pattern_duration` (the pattern's logical duration in seconds), `score_time` (cumulative score-level logical time in seconds), and `mix` (the final score buffer). This keeps rendered length and scheduling duration separate so a future effect can produce a rendered tail without moving the next pattern's start. Per-command global-state snapshots, phase continuity, and absolute rounded step boundaries are unchanged.

## D36 — Patterns are placed on a continuous logical time grid

On commit, the pattern is mixed into the score buffer at `round(score_time * sr)`, the score buffer grows to cover any rendered tail, and `score_time` advances by the pattern's exact logical duration in seconds rather than by an independently rounded sample count. This prevents cumulative rounding drift across patterns. `finish` commits any trailing open pattern and then performs the existing complete-mix range validation.

## D37 — Pattern and command logical durations

A command's logical duration is `command_len * step_seconds`, where `command_len` follows the existing longest-slot-backed-sequence rule (including the one-step rule when no slot is referenced). A pattern's logical duration is the maximum logical duration of its concurrent commands, not their sum. The rendered pattern length remains the existing independently rounded `round(command_len * samples_per_step)`.

## D38 — Existing score semantics are preserved

Timing (`bpm`/`step`), scale/root/mode, pitch/degree/transpose/amp, slot resolution and persistence, validation of values and ranges, WAV output, and playback are unchanged. The only new structure is pattern grouping and sequential placement; commands within a pattern continue to mix at local time zero, and each command still starts its oscillator phase at zero.
