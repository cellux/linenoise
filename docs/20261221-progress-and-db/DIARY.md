# Diary

This file is an append-only log of completed work for the milestone specified
in `PLAN.md`.

## Rules

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the implementing agent can pick up
  where it left off.

## 2026-12-21 17:45 UTC

Implemented both features of `PLAN.md`.

### Feature 1 — Console progress bars (`indicatif`)

- Added `indicatif = "0.17"`.
- New `src/progress.rs`: `RenderProgress` / `NoopRenderProgress` /
  `BarRenderProgress` (hidden until `set_total`, monotonic concurrent `inc`,
  `finish` + `Drop` clearing), `ProgressUi` / `TerminalProgressUi` (stderr TTY
  detection), `PlaybackBar`, `format_playback_time`, and `NeverShutdown`.
- Moved the `Shutdown` trait into `progress.rs` and re-exported it from
  `watch`; `SignalShutdown` stays in `watch.rs`.
- `src/eval`: added `RenderOutcome` and
  `render_with_progress(source, progress, shutdown)`; threaded progress and
  cancellation through `render_patterns`, `render_with_buses`,
  `render_command`, `render_bus`, `execute_program`,
  `execute_program_blocks`, and `execute_post_bus` with exact total-work
  accounting (`PROGRESS_CHUNK = 4096`).
- `src/playback.rs`: added `PlaybackProgress` and
  `PlaybackSession::progress()`.
- `src/app.rs`: added `run_with_io` / `compile_with_progress` and the
  rendering -> playing bar lifecycle with a 50 ms poll loop.
- `src/watch.rs`: added `run_with_progress` / `run_system_with_io` with the
  full bar lifecycle (`clear` before debounce, `Rendering` drop before error
  reporting or playback, `suspend` around diagnostics, clear on shutdown).
- `src/main.rs`: installs `SignalShutdown` and calls `run_with_io` with
  `TerminalProgressUi::stderr()`.

### Feature 2 — Universal `db` suffix and linear DSP scalars

- `src/params.rs`: `scan_db_unit` + `db_to_linear`; `strict_number` now
  accepts `db`; `TimedExpr::Db`; signed/unsigned/postfix `db` in `TimedParser`.
- `src/expr.rs`: `Expr::Db` and signed/unsigned/postfix `db` parsing.
- `src/signal_expr.rs`: `RawSignalExpr::Db` and the same grammar, including
  chord elements and duration mode.
- `src/eval`: `ResolvedSignal::Db`, `SignalTrack::Db` + `fold_db`, and every
  visitor (slots, purity, env-duration, taps, post-bus, constant folding,
  chord counting).
- Migrated `eq gain`, `compress threshold/knee`, `gate threshold/range`,
  `limit ceiling/gain`, and `clip ceiling/drive` to linear scalars.
- Unified `dsp::db_to_lin` on `10^(db/20)`.
- Migrated all affected `examples/*.ln`, `examples/*.md`, `src/eval/tests.rs`,
  `tests/cli.rs`, and `README.md` call sites to `db` suffixes (noting that
  `clip knee`, `sh threshold`, and block/word `gain` are *not* dB parameters).

### Verification

- `cargo test`: 567 lib + 44 CLI tests pass; `cargo clippy --all-targets`
  clean.
- Golden equivalence: every `examples/*.ln` was rendered with the pre-change
  binary (git worktree at `ffe99e1`) and the new binary; all 35 outputs match
  sample-for-sample with max difference `0`.
- TTY check via `script`: the `Rendering [...] N%` bar draws in place on a
  pseudo-TTY and clears on completion.
- Non-TTY check: rendering with piped stderr emits no progress or ANSI bytes
  (covered by `non_tty_render_emits_no_progress_bytes`).
- Ctrl-C: repeated SIGINT during renders exits `0`, prints nothing, and leaves
  no WAV file.

## HANDOFF

No pending work. The features in `PLAN.md` are implemented, tested, and
verified against the pre-change reference renders.
