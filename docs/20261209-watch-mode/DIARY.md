# Diary

This file is an append-only log of completed implementation work. Every entry
shall contain a timestamp, and earlier entries must never be edited. Pending work
is tracked in a single `HANDOFF` section at the end of the file, which is updated
before every context flush.

## 2026-12-09T19:49:19Z — Watch mode implemented

Implemented all nine phases from `PHASES.md`; design rationale is in
`DECISIONS.md`.

Changed files:

- `Cargo.toml` / `Cargo.lock`: added `notify = "=8.2.1"` and `ctrlc = "3.5"`,
  with `notify-types` locked to `2.1.0` for rustc 1.85.1 compatibility.
- `src/cli.rs`: `Invocation.watch`, `-w`/`--watch` parsing before or after the
  input, repeated-watch rejection, `-o`/watch mutual exclusion, an updated two-
  form `USAGE`, and parser tests.
- `src/playback.rs`: new `PlaybackSession` (`wait`/`cancel`) and `Player::start`
  with a provided one-shot `Player::play`; refactored CPAL into an owned
  `CpalSession` with cancellation state, the retained drain/deadline semantics,
  and added conversion/cancellation/one-shot-adapter tests.
- `src/watch.rs`: new module with the pure `Debounce` timer, injectable
  `EventSource`/`Shutdown`/`Reporter` boundaries, `WatchOptions`, the
  `notify`-backed `NotifyWatcher` with resolved-target filtering, the
  `ctrlc`-backed `SignalShutdown`, the injectable `watch::run` control loop, and
  `watch::run_system`; unit tests cover debounce coalescing, event filtering, and
  the control loop's playback/compile/error/removal/shutdown behavior.
- `src/app.rs`: `run` dispatches to watch mode after resolution; one-shot
  playback tests adapted to a fake session.
- `src/lib.rs`: exposes the `watch` module.
- `tests/cli.rs`: watch/`-o` rejection before touching the destination, repeated
  watch options, usage text, and missing-input failure.
- `README.md`: watch-mode CLI forms, mutual exclusion, and a "Watch mode" section
  documenting immediate stop, the 250 ms debounce, invalid-edit and removal
  behavior, filtering, and Ctrl-C termination.

Verification (all run from the repository root):

- `cargo fmt --all` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 169 unit tests and 24 CLI tests pass.
- Manual smoke tests with `examples/first.ln -w`: immediate playback; an invalid
  edit (direct write and atomic `mv` replacement) reported
  `lnc: ...song.ln:2: unexpected character 'i' in expression` and kept running;
  removal reported `cannot read ...` and recreation was accepted; unrelated files
  in the directory were ignored; Ctrl-C exited with status 0.

## HANDOFF

All phases are complete. No pending work.
