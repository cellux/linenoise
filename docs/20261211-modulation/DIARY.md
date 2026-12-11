# Diary

This file is an append-only log of completed implementation work. Every entry
shall contain a timestamp, and earlier entries must never be edited. Pending
work is tracked in the single `HANDOFF` section at the end of the file, which is
updated before each context flush.

## 2026-12-11T08:05:00Z — Note voices, envelopes, slides, and modulation

Implemented all ten phases from `PHASES.md`; design rationale is in
`DECISIONS.md`.

Changed files:

- `src/source.rs` (new): the `Curve` type (`lin` and the endpoint-safe fixed
  `k=5` `exp` ease-out), the generic `EnvelopeRecipe` with
  attack/decay/sustain/release segments and immediate release from the current
  value, and the `SlideRecipe`.
- `src/params.rs`: added unit-aware `TimedExpr`/`TimedValue`/`Unit` with typed
  duration arithmetic, `parse_duration_curve` for `DURATION:CURVE` values,
  `SourceApp`/`SlideDir`/`parse_source_app` for `~name`, `~s<target`, and
  `~s>target`, and `parse_tie_expr`. Removed the old multiplier `DurationSpec`.
- `src/score.rs`: added trailing-backslash logical-line folding that preserves
  the first physical line and rejects a dangling continuation, classified colon
  definitions into ordinary slots and `adsr`/`slide` source declarations, and
  rejected unknown spaced constructors.
- `src/builtin.rs`: added a `modulatable` flag (true for `pitch` and `amp`),
  made `dur` a unit-typed builtin whose default is dynamic, and added the
  command-only `tie` builtin.
- `src/eval.rs`: the core rework. `step` and `dur` are timed expressions;
  materialized note events carry cumulative onsets, absolute durations, tie
  state, scalar/source values, and envelope scales. Notes resolve into tie
  groups, and each group builds a phase-zero voice with constant, interpolating
  slide, or envelope pitch and amplitude tracks. Voices are rendered
  independently and summed, with abrupt scalar stops or envelope release tails.
  Pattern logical duration is the sum of steps while the rendered buffer grows
  to hold tails; fill stops at the logical end. Variable expansion now falls
  back to a builtin's declared default for an unbound name, so `step=$step*&s`
  sees the inherited step.
- `src/lib.rs`: registered the new `source` module.
- `examples/*.ln`: migrated `durations.ln` to absolute unit-aware durations and
  added `voices.ln`, `modulation.ln`, and `multiline.ln`.
- `tests/cli.rs`: migrated the duration fixtures to unit-aware syntax and added
  envelope-tail and tied-voice WAV coverage.
- `README.md`: documented voices, ties, absolute `step`/`dur`, typed durations,
  sources (`adsr`/`slide`), modulation, and line continuation, and updated the
  builtin table and examples.
- `docs/20261211-modulation/PHASES.md`, `DECISIONS.md`: recorded the phase plan
  and nine durable decisions.

Verification (all run from the repository root):

- `cargo fmt --all -- --check` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 163 unit tests and 29 CLI tests pass, including the new
  envelope, tie, slide, source, line-continuation, and example-render coverage.
- `cargo build --release` and `lnc <example> -o /tmp/...` for all nine examples
  — every render succeeds.
- Manual error smoke: a tied first note, a tie after an untied rest, a `tie=.`,
  a mismatched envelope/slide constructor, an arriving slide that does not fit,
  and a dangling continuation each report a source line.

Playback and watch remain hardware-independent: their behavior is covered by
the existing fake-player unit tests, with no source changes beyond the shared
compile boundary.

## HANDOFF

All phases are complete. No pending work.
