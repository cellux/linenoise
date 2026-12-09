# Diary

This file is an append-only log of completed implementation work. Every entry
shall contain a timestamp, and earlier entries must never be edited. Pending work
is tracked in a single `HANDOFF` section at the end of the file, which is updated
before every context flush.

## 2026-12-09T20:03:24Z — Pattern fill for shorter commands

Implemented all five phases from `PHASES.md`; design rationale is in
`DECISIONS.md`.

Changed files:

- `src/eval.rs`: split command preparation into `CommandRecipe` (parsed,
  slot-resolved inputs plus captured step timing) and `CommandValues`
  (materialized per-note pitch, amp, boundaries, logical duration), with
  `PreparedCommand` pairing a recipe with its natural values. Added
  `CommandRecipe::materialize(note_count)`, `fill(pattern_samples)`, and
  `fill_note_count`. `commit_pattern` now computes the pattern's rendered length
  from natural values, cycles every shorter command to it, and stores
  `rendered_len` on `Pattern`; `synthesize_pattern` sizes its buffer from that
  length and clips note ends. Added tests for a cycled shorter command, a cycled
  constant command, clipped overshoot, the motivating score, and updated the
  superseded "shorter commands keep their own durations" test to assert the new
  fill behavior.
- `tests/cli.rs`: added a WAV integration test for the motivating score
  (4-second length and sustained summed peak).
- `README.md`: rewrote the command/pattern duration paragraph to describe
  natural length, pattern filling, and clipping, and updated the
  `examples/first.ln` example to the motivating score.
- `examples/first.ln`: the motivating score, which now cycles its pedal line.

Verification (all run from the repository root):

- `cargo fmt --all` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 172 unit tests and 25 CLI tests pass.
- `lnc examples/first.ln -o /tmp/loop-check.wav` — 4.000 s at 48 kHz stereo with
  a ~0.50 peak in every one-second window (previously 0.50 then 0.10 for the
  remaining three seconds).
- Watch smoke test on a copy: valid edits recompiled silently, an invalid
  `dur=0` edit reported the source line and kept running, and Ctrl-C exited 0.

## HANDOFF

All phases are complete. No pending work.
