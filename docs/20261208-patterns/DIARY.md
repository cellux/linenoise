# Diary

This file is an append-only log of completed implementation work. Every entry must contain a timestamp, and earlier entries must never be edited. Pending work is tracked in a single `HANDOFF` section at the end, which is updated before every context flush.

## 2026-12-08 21:45 UTC — Sequential patterns implemented

Implemented the plan in `PLAN.md`, completing Phases 1-8 in `PHASES.md`.

- **Parser** (`src/score.rs`): `parse` now returns `Vec<Item>` where `Item::Separator` retains blank and whitespace-only lines and `Item::Statement` wraps the existing statements. Comment-only lines emit nothing, runs of blank lines collapse to a single separator, and every statement keeps its source line. Unit tests cover separator retention, whitespace-only separators, comment-only lines not separating, consecutive-blank collapsing, and a comment between blank lines.
- **Structural state machine** (`src/eval.rs`): added `pattern_open`, `pattern`, `pattern_duration`, and `score_time` state and an `exec_item` dispatcher. A command opens and joins a pattern; a separator commits it (a no-op when none is open); settings and slot definitions execute only while no pattern is open and otherwise fail at their own line with "must appear before a pattern or after a blank line". `seen_music` still enforces the top-level-only, single-declaration `sr`/`ch`/`bits` rules before the first slot definition or command.
- **Pattern-local rendering**: `render_command` mixes into the pattern buffer at local time zero and records `pattern_duration` as the maximum `command_len * step_seconds`. Per-command phase, absolute rounded step boundaries, slot resolution, and global-state snapshots are unchanged.
- **Commit and placement**: `commit_pattern` mixes the rendered buffer into the score mix at `round(score_time * sr)`, grows the mix for any rendered tail, advances `score_time` by the exact logical duration, and clears the pattern. `finish` commits a trailing open pattern and then performs the existing complete-mix range validation, so logical duration and rendered length stay separate for future effect tails.
- **Docs**: `DECISIONS.md` records D33-D38, `PHASES.md` records the eight phases, and the README documents blank-line separators, global declaration placement, concurrency within patterns, and the continuous logical-time placement rule.
- **Examples**: added `examples/patterns.ln` with two sequential patterns and refreshed the `examples/scales.ln` header, which is now a sequence of patterns because of its blank lines.
- **Tests**: 102 unit tests (15 new pattern/structural tests, plus the parser tests, and three former single-buffer tests updated to commit patterns with blank lines) and 15 end-to-end CLI tests, including new sequential-pattern WAV and shipped-example coverage. `cargo fmt --check` and `cargo clippy --all-targets` are clean and the full suite is green (117 tests).

## HANDOFF

No pending work. All plan completion criteria are implemented and covered by hardware-independent tests.
