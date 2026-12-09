# Decisions

This file records the durable design decisions that shape implementation across
phases. Decisions remain in force until explicitly superseded; superseded
decisions are retained and linked to their replacements. Progress belongs in
`DIARY.md`, not here.

## D1 — Watch mode is a first-class parsed invocation

`cli::Invocation` gains a `watch: bool`. `-w` and `--watch` are parsed with `-o`
before or after the single input, and `watch && output.is_some()` is rejected as
a usage error during parsing, so an invalid invocation never touches a source
file, output path, or audio device. `cli::resolve_input` remains the single
startup path-resolution step; watch mode receives the already-resolved path and
never re-resolves it.

## D2 — Playback is a cancellable session boundary

`Player::start` returns a `PlaybackSession` that polls for completion
(`wait(timeout) -> Ok(bool)`) and cancels (`cancel`). A provided `Player::play`
adapter starts a session and polls it to completion, preserving one-shot
behavior and existing call sites. The CPAL session owns the stream and a shared
cancellation/stopped/error state; `cancel` sets the flag, notifies waiters, and
drops the stream, and the deadline/drain-margin runtime-error semantics of the
old blocking `play` are retained inside the session.

## D3 — The watch loop is injectable and free of sleep-based tests

Orchestration is `watch::run`, which depends only on `Player`, `EventSource`,
`Shutdown`, and `Reporter` trait objects plus `WatchOptions`. `watch::run_system`
wires those to `notify`, `ctrlc`, and stderr. Tests drive the loop with fake
sessions, a fake event channel, a manual shutdown flag, and a collecting
reporter, and use small debounce/poll durations instead of real 250 ms sleeps.
The pure `Debounce` timer is exercised directly with explicit `Instant`s.

## D4 — The watcher observes the parent directory and filters to the resolved file

The parent directory is watched non-recursively (so atomic-save renames,
removal, and recreation are visible), and events are filtered to the resolved
file by canonical path when available and otherwise by parent directory plus
file name as supplied. Only `Create`, `Modify`, and `Remove` kinds are relevant;
unrelated files and access events are ignored. Backend setup errors are fatal;
recoverable backend errors are reported and watching continues; a disconnected
stream is fatal.

## D5 — Debounce is a fixed 250 ms quiet period with a short poll

The production quiet period is 250 ms. The control loop caps every blocking wait
at a 50 ms poll interval so Ctrl-C and playback completion are noticed promptly,
and it recomputes the remaining quiet period on each wake. The first relevant
change cancels playback and arms the timer; further changes reset it; one
recompile of the latest file contents follows; a change that arrives during that
recompile is seen on the next iteration and starts a new debounce, so nothing is
dropped or multiplied.

## D6 — Watch-mode failures are reported, not fatal

`app::compile` diagnostics keep their resolved path and source line and are sent
to the injected `Reporter` (`lnc: ...` on stderr in production). Compile, read,
playback-start, and runtime-stream failures leave playback stopped and keep the
loop running. Only invalid CLI arguments, an initially missing input, watcher
setup failure, an unexpectedly closed event stream, and unrecoverable
control/shutdown failures are returned as process-fatal errors.

## D7 — Dependencies are pinned to the toolchain

The project builds with rustc 1.85.1. `notify` is pinned to `=8.2.1` and
`notify-types` is locked to `2.1.0`, and `ctrlc` to `3.5`, because newer
releases require a newer compiler. This preserves the repository's current
toolchain without changing its edition or resolver.

## D8 — One-shot behavior is untouched

Without `-w`, CLI parsing, input resolution, compilation, explicit WAV atomic
replacement, and one-shot playback are unchanged; `-o` still writes the exact
path and never plays. Watch mode adds no implicit WAV and never touches an output
path.
