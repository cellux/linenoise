# Diary

This file is an append-only log of completed implementation work. Every entry
must contain a timestamp, and earlier entries must never be edited. Pending work
is tracked in a single `HANDOFF` section at the end of the file, which is
updated before every context flush.

## 2026-12-09T06:15:13Z — Variable note durations implemented

Implemented all six phases from `PHASES.md`; design rationale is in
`DECISIONS.md`.

Changed files:

- `src/params.rs`: added `SeqKind::Duration` (numeric base-36, `.` rejected),
  the reusable `DurationSpec` representation with `parse_duration_spec`,
  `DurationSpec::one`, `slots`, and a rest-rejecting `eval`, plus unit tests for
  base-36 mapping, cycling, holding, rest rejection, and expression arithmetic.
- `src/eval.rs`: `prepare_command` now parses an optional `dur` (duplicate
  detection, `sine`-only, default `1`), resolves its slots through the command
  prefix, includes the duration sequence in the command note count, evaluates a
  strictly positive finite multiplier per note, and computes cumulative rounded
  boundaries with an exact summed logical duration. Added `to_sample_index` for
  checked, non-saturating boundary conversion. Added 20 tests covering defaults,
  constants and rationals, base-36 slots, prefix resolution, note counts,
  interaction with every parameter sequence, cycling/holding, cumulative vs
  per-note rounding, zero-sample notes, rests, phase continuity, concurrency,
  pattern duration, selections, and invalid/overflow diagnostics.
- `tests/cli.rs`: added 4 end-to-end WAV tests — variable durations, the
  durations example, `dur=1` byte-identical to omitting `dur`, and an invalid
  duration leaving an existing destination untouched.
- `README.md`: documented `dur`, numeric base-36 duration slots, expression
  arithmetic, validation rules, cumulative note boundaries, and zero-sample
  notes; linked the new example.
- `examples/durations.ln`: new example with a duration sequence and a fast,
  held arpeggio.

Verification (all run from the repository root):

- `cargo fmt --all` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 150 unit tests and 22 CLI tests pass.
- `cargo run -- examples/durations.ln -o /tmp/durations.wav` — 75 000 frames of
  48 kHz stereo, peak 6 554 (≈0.2 full scale), within range.

## HANDOFF

All phases are complete. No pending work.
