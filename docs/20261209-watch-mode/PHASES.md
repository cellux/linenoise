# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently
testable phases. Completed phases are never rewritten; progress belongs in
`DIARY.md`, while enduring design decisions belong in `DECISIONS.md`.

## Phase 1 — CLI invocation model

Add `watch: bool` to `cli::Invocation` and `-w`/`--watch` parsing with repeated
watch rejection, `-o` mutual exclusion in either order, updated `USAGE`, and
parser tests for both watch forms before and after the input plus every new
error.

## Phase 2 — Cancellable playback boundary

Replace `Player::play` with a `start`-a-session boundary and a `PlaybackSession`
that polls for completion and cancels. Keep a provided one-shot `play` adapter,
refactor the CPAL implementation into a stream-owning session with cancellation
state and the existing deadline/drain semantics, and retain the configuration,
native-format, drain, and conversion tests.

## Phase 3 — Debounce and event-source boundaries

Add the pure, timestamp-driven `Debounce` timer and the injectable `EventSource`
/ `Shutdown` / `Reporter` traits with `WatchOptions` timing knobs and `Default`
production timings. Unit-test the quiet-period and burst-reset rules without
sleeping.

## Phase 4 — Filesystem watcher

Add the `notify`-backed parent-directory watcher, resolved-target filtering for
create/modify/remove/rename events, unrelated-path and irrelevant-kind
rejection, and fatal setup errors. Unit-test the pure target/kind filter.

## Phase 5 — Watch orchestration

Add the injectable control loop: immediate initial compile/play, immediate stop
on the first relevant change, 250 ms debounce, coalescing of in-flight changes,
non-fatal compile/read/start failures that leave playback stopped, live
replacement playback, and fatal closed-stream errors. Cover it with fake player,
session, event source, shutdown, and reporter boundaries.

## Phase 6 — Portable shutdown

Add the `ctrlc`-backed `SignalShutdown` installed only at the watch entry point,
with an injectable manual shutdown for tests, and verify cancellation and joining
of the active session on termination.

## Phase 7 — Application and integration coverage

Dispatch watch mode from `app::run` without disturbing one-shot WAV or playback,
and add `tests/cli.rs` coverage for watch/`-o` rejection before compilation,
repeated watch options, usage text, and missing-input failure.

## Phase 8 — Documentation

Document watch mode, its 250 ms debounce, playback-only restriction, invalid-edit
behavior, removal/recreation handling, and Ctrl-C termination in `README.md`,
updating the CLI and example blocks.

## Phase 9 — Verification

Run formatting, linting, the full hardware-independent test suite, and manual
watch smoke tests (immediate playback, edit-triggered recompile, atomic-save
replacement, invalid-edit diagnostics, removal/recreation, Ctrl-C exit).
