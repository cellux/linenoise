# Diary

This file is an append-only log of completed work.

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the implementing agent can pick up
  where it left off.

## 2026-12-20T10:42:57Z — milestone implemented

Completed all phases in `PHASES.md`:

- `&NAME:` / `~NAME:` colon definitions; bare `NAME:` is a parse error
  (D1).
- `src/signal.rs` general signal-expression parser with tight slide binding
  (D2, D3).
- `src/params.rs` shared `try_parse_note_literal`; removed `PitchSpec`,
  `parse_pitch`, `parse_base`, `SourceApp`, and `parse_source_app`.
- `transpose` is modulatable (D5).
- `src/eval.rs` rewritten around `ResolvedSignal` / `SignalParam` /
  `SignalTrack`: direct-MIDI `pitch`, per-parameter tied rests, `gate +
  max(release)` lifetime, and two-layer division/non-finite validation
  (D4, D6, D7, D8).
- All `examples/*.ln`, unit tests, `tests/cli.rs`, and `README.md` migrated;
  `modulation.ln` now showcases general signal expressions.
- `cargo test` green (189 unit + 31 integration); `cargo clippy --all-targets`
  clean; `cargo fmt` applied.

## HANDOFF

No pending work.
