# Phases

This file turns `PLAN.md` (the milestone specification) into an ordered set of
implementable, independently testable phases.

Progress is recorded separately in the append-only `DIARY.md`, and design
decisions that stay in force across phases live in `DECISIONS.md`.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Sigil-prefixed colon definitions — DONE

- `src/score.rs`: classify `&NAME: VALUE` as a slot, `~NAME: VALUE` as a source
  (validating the constructor), and reject bare `NAME:`.
- Tests: sigil parsing, empty/invalid names, unknown/empty constructors, and
  settings values containing colons.

## P2 — Shared note-literal parsing — DONE

- `src/params.rs`: factor `try_parse_note_literal`; reimplement `parse_root`
  with it; remove `PitchSpec`, `parse_pitch`, `parse_base`, `SourceApp`, and
  `parse_source_app`.

## P3 — General signal-expression parser — DONE

- New `src/signal.rs`: `RawSignalExpr`, `parse_signal_expr`, tight slide
  binding, note literals in `pitch` only, `~` rejected inside slide targets.
- Tests: precedence, tight binding, target restrictions, note folding.

## P4 — Modulatable `transpose` — DONE

- `src/builtin.rs`: `transpose.modulatable = true` and updated tests.

## P5 — Resolved signals and runtime tracks — DONE

- `src/eval.rs`: `ResolvedSignal`, `SignalParam`, `SignalTrack`, per-parameter
  rest handling, direct MIDI `pitch`, `degree` scalar tracks, `gate +
  max(release)` voice lifetime, eager and per-sample division/non-finite
  checks.

## P6 — Migrate examples, tests, and documentation — DONE

- All `examples/*.ln` use `&name:` / `~name:`; `modulation.ln` shows general
  signal expressions and a compound slide target.
- `src/*` unit tests, `tests/cli.rs`, and `README.md` updated.

## P7 — Edge-case coverage — DONE

- Unit + integration tests for every item in `PLAN.md` Section 5.
