# Diary

This file is an append-only log of completed implementation work. Every entry
must contain a timestamp, and earlier entries must never be edited. Pending work
is tracked in a single `HANDOFF` section at the end of the file, which is
updated before every context flush.

## 2026-12-09T04:57:11Z — Score selection implemented

Implemented all six phases from `PHASES.md`; design rationale is in
`DECISIONS.md`.

Changed files:

- `src/score.rs`: added `Item::SelectionStart` / `Item::SelectionEnd`,
  recognized trimmed standalone `/` and `.` lines before statement parsing, and
  made `parse` stop at the first end marker. Added parser tests for exact
  recognition, comments, marker-like lines with extra tokens, and parse stop.
- `src/eval.rs`: replaced eager command rendering with eager preparation
  (`PreparedCommand`: per-step pitch/amp, sample boundaries, exact logical
  duration) plus lazy per-pattern synthesis. Added the marker state machine
  (`/` commits and clears collected patterns; `.` commits and finalizes), kept
  mutable score state across markers, and rendered retained patterns on a fresh
  timeline from time zero. Added 19 selection tests covering discard, goalpost
  moves, prefix/suffix, concurrency, sequential placement, empty and
  declaration-only intervals, parse stop, error boundaries, and mix range.
- `src/app.rs`: added a hardware-independent playback dispatch test proving
  only the selected render reaches the fake player.
- `tests/cli.rs`: added end-to-end WAV tests — selected output is byte-identical
  to the selected-only score, prefix selection with a terminating `.`, and a
  failed selected command leaving an existing destination untouched.
- `README.md`: documented marker syntax, placement, timing, parse stop, and
  output behavior.
- `examples/selection.ln`: new example with a discarded lead-in, a moved
  goalpost, a selected phrase, and ignored trailing source.

Verification (all run from the repository root):

- `cargo fmt --all` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 125 unit tests and 18 CLI tests pass.
- `cargo run -- examples/selection.ln -o /tmp/selection.wav` — 0.4 s of 48 kHz
  stereo, byte-identical to rendering only the selected phrase.

## HANDOFF

All phases are complete. No pending work.
