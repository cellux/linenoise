# Watch mode for `lnc`

## 1. Objective

Add `-w`/`--watch` to the `lnc` command-line compiler. Watch mode compiles and plays the specified score immediately, then monitors that score file and recompiles/plays the latest valid version after changes. It is intended for interactive composition and auditioning while preserving the existing one-shot playback, explicit WAV output, score language, rendering, and diagnostic behavior.

Watch mode is playback-only: it is mutually exclusive with `-o OUTPUTFILE`. Existing invocations without `-w` retain their current one-shot behavior, and explicit `-o` output remains unchanged.

## 2. User-visible behavior

### CLI

Support these forms:

```text
lnc input.ln -w
lnc -w input.ln
lnc input.ln --watch
lnc --watch input.ln
```

`-w` and `--watch` are equivalent, take no value, and may appear before or after the single input path. Reject repeated watch options, `-w`/`--watch` combined with `-o`, repeated or malformed `-o`, unknown options, missing input, and extra positional arguments with the existing usage-diagnostic style.

The parsed invocation should explicitly represent watch mode, for example with `watch: bool`, while retaining the existing optional exact output path. `-o` remains valid without watch and continues to use the exact path supplied. No implicit WAV is created by playback or watch mode.

Use the existing input resolution rules before starting watch mode: first try the exact supplied path, then try `<path>.ln` only when the supplied path has no extension. If neither exists at startup, fail immediately. Once resolved, watch that resolved score file rather than repeatedly resolving a different path.

### Initial compile and subsequent changes

When watch mode starts with an existing file:

1. Compile and render it immediately.
2. If compilation and playback succeed, begin/continue watching.
3. If compilation or playback fails, print the diagnostic and remain active, waiting for a later change.

Only playback is available in watch mode. As soon as a relevant file change is detected, stop the current playback before beginning the 250 ms debounce interval. This immediate silence is the auditory cue that the change was detected. Compile the latest file after the quiet period and start playback when the new render is valid. If recompilation or replacement playback fails, playback remains stopped; report the failure and keep watching. Playback failures are reported in the same non-fatal way while the watch process remains active.

The watcher monitors only the resolved score file itself. Relevant file modifications, atomic-save replacement events, creation/reappearance of the file, and removal/rename events should be handled where the watcher backend exposes them. If the file later disappears, the process continues waiting; when the file appears again, the next debounced attempt reads and compiles it. A failure to read a temporarily absent file is non-fatal after startup.

### Debouncing and coalescing

Use a fixed 250 ms quiet period. The first relevant filesystem event starts the debounce timer; additional relevant events during that period reset the timer. One recompilation is performed after the file has been quiet for 250 ms, regardless of how many editor events occurred.

Changes arriving while compilation or playback transition is in progress are remembered. After the current operation, the latest pending change is coalesced into one further debounced recompilation rather than being dropped or causing one compile per event. The first relevant event stops current playback; subsequent events do not start additional stop operations. A valid render starts new playback, while failed renders leave playback stopped.

### Shutdown

`Ctrl-C`/SIGINT stops active playback, closes the watcher, and exits successfully. The process must not leave the audio stream or watcher thread running after shutdown. Watcher shutdown and playback cancellation must also unblock any waits in progress.

## 3. Proposed architecture

### Invocation parsing and dispatch

Extend `cli::Invocation` and `cli::parse` with a watch flag. Keep option parsing independent of execution so normal and watch paths can be tested without audio hardware. Enforce `watch && output.is_some()` as a usage error, preferably during parsing so no source file or output device is touched for an invalid invocation. Update `USAGE` to show both output and watch forms clearly.

Keep `cli::resolve_input` as the single startup path-resolution operation. `app::run` should continue to handle one-shot explicit WAV or playback dispatch. Add a separate watch entry point or watcher orchestration layer that parses/resolves once, compiles through the existing `app::compile`, and repeatedly dispatches playback.

### Cancellable playback boundary

The current `Player::play(Render)` API blocks until a render completes, which cannot support replacing a render while it is playing. Refactor the playback abstraction to expose a cancellable session while preserving a blocking one-shot adapter. The production boundary should provide operations equivalent to:

- start a validated `Render` and return a playback session/handle;
- wait for normal completion or a playback error;
- request cancellation and wait for the stream to stop.

The CPAL implementation should retain the existing exact device configuration and native-format selection rules. Its shared callback state should include a cancellation flag or equivalent stop signal. The audio callback should stop draining samples and notify waiters when cancellation is requested; the session owns the CPAL stream until it has stopped. Normal playback should still wait through the existing drain margin, surface runtime stream errors, and drop the stream after completion.

The trait should be small and injectable. Existing fake-player tests can be adapted to a fake session that records starts, supports cancellation, and allows tests to control completion/errors. One-shot `app::run` can start a session and wait for it, while watch mode keeps the current session handle so the first relevant file event can cancel it immediately.

On the first relevant file event, cancel the current session before debounce and compilation, even though the changed file may ultimately be invalid. Do not start a replacement until a complete valid render is available. If compilation or replacement startup fails, leave playback stopped rather than attempting rollback. Cancellation and session joining must not block indefinitely and must respond to shutdown.

### Watch event source

Add a cross-platform filesystem watcher dependency, preferably `notify`, and isolate it in a small watcher module or helper. Watch the parent directory when necessary so atomic editor saves, removal, and recreation of the resolved file can be observed. Filter events to the resolved file path and relevant create/modify/remove/rename events; ignore unrelated files in the directory.

Convert backend callbacks into an internal channel of relevant file-change notifications. Keep watcher callback work minimal and perform debounce, compilation, playback replacement, and error reporting in the watch-control loop. Watcher setup errors are fatal at startup; ordinary event-stream errors should be reported and treated according to the backend's continued-watching capability.

The watch-control loop should have explicit states for:

- waiting for the first successful render/playback;
- playing the current valid render;
- stopping playback after the first relevant file event;
- debouncing a file change;
- compiling a debounced change;
- replacing playback;
- shutdown.

The implementation may use a single control thread plus a watcher event channel and playback session handles. It must remain responsive to both filesystem events and SIGINT while playback is active; a blocking one-shot `play` call cannot be used as the watch loop's only control path.

### Debounce and latest-change handling

Implement the 250 ms debounce with monotonic time and channel timeouts or an equivalent mechanism. Relevant events received before the quiet deadline extend that deadline. Events received during compilation, cancellation, or session startup set a pending-change flag and are consumed by the same debounce logic after the current operation. Coalesce multiple pending events and compile only the latest file contents.

A removal event may lead to a read/compile error if the file is absent at the debounce deadline. That error is non-fatal after startup, leaves valid playback untouched, and does not disable future create/modify events for the watched path.

### Error and output handling

Retain source diagnostics from `app::compile`, including the resolved input path and source line. In watch mode, print each failed attempt to stderr with an `lnc:` prefix or equivalent consistent diagnostic, but do not return the error as a process-fatal result. Return fatal errors for invalid CLI arguments, an initially missing input, inability to establish the watcher, and unrecoverable shutdown/control failures.

No output path is touched in watch mode. Successful renders go only to the cancellable playback boundary. Existing WAV atomic replacement and non-watch playback behavior remain unchanged.

### Signal handling

Install a portable Ctrl-C/SIGINT handler, using a small cross-platform signal dependency if needed, that sends a shutdown message to the watch-control loop rather than performing filesystem or CPAL operations inside the signal handler. The control loop cancels and joins active playback, drops the watcher, and exits successfully. Avoid global test interference by keeping signal registration at the executable/watch entry boundary and using injectable shutdown channels in unit tests.

## 4. Testing strategy

### CLI parser tests

Add tests for:

- `-w` and `--watch` before and after the input;
- watch-only invocations producing `watch=true` and no output;
- repeated `-w`/`--watch` rejection;
- `-o` and watch in either order being rejected as mutually exclusive;
- existing `-o` forms and errors remaining unchanged;
- unknown options, missing input, extra positional arguments, and usage text.

### Watcher and debounce tests

Keep normal tests hardware-independent by injecting a file-event source or testing a pure debounce/coalescing helper. Cover:

- one relevant event causing one compile after 250 ms of quiet;
- bursts of events resetting the quiet timer and causing one compile;
- unrelated paths being ignored;
- create/modify/remove/rename/reappearance events for the resolved path;
- changes arriving while compilation or playback replacement is active setting one pending rerun;
- an initially absent input failing immediately while a later disappearance remains non-fatal;
- shutdown waking a debounce wait and ending the loop promptly.

Use a controllable clock or event timestamps where practical so tests do not depend on sleeping for real 250 ms.

### Playback-session tests

Extend the playback abstraction tests with a fake session/player to verify:

- a render starts immediately at watch startup;
- a valid replacement cancels the previous session before starting the new one;
- the first relevant change stops the current session before debounce;
- an invalid recompilation leaves playback stopped while watch mode continues;
- a replacement-start failure leaves playback stopped while watch mode continues;
- playback errors are reported without terminating watch mode;
- pending changes during playback are not lost or multiplied;
- shutdown cancels and joins the active session.

Retain the existing CPAL configuration, native-format conversion, stream-draining, and runtime-error tests. Actual device playback remains manual or explicitly opted in.

### Integration tests

Add hardware-independent application tests with temporary score files and fake compiler/player/watcher boundaries covering:

- initial playback and one changed render;
- rapid writes resulting in one replacement;
- invalid intermediate content followed by a valid correction;
- removed and recreated files;
- selection of the resolved `.ln` fallback path;
- `-w`/`-o` mutual exclusion before compilation;
- Ctrl-C shutdown behavior through an injected shutdown event.

Avoid tests that rely on the real system audio device or nondeterministic filesystem timing. Keep existing one-shot CLI, WAV, rendering, and playback regression tests green.

### Manual smoke tests

Where an audio device is available, manually verify:

- `lnc -w examples/first.ln` plays immediately;
- editing and saving the file replaces playback after the quiet period;
- rapid editor saves produce one restart after the initial immediate stop;
- invalid edits stop playback immediately, then report errors without starting replacement playback;
- Ctrl-C stops playback and exits;
- explicit `-o` remains one-shot and is rejected with `-w`.

## 5. Implementation sequence

1. Extend the CLI invocation model, usage text, and parser tests with `-w`/`--watch` and `-o` mutual exclusion.
2. Refactor the playback trait and CPAL implementation into a cancellable playback-session boundary while preserving one-shot behavior and existing audio contracts.
3. Add a testable debounce/coalescing state machine and injectable watcher-event source.
4. Add the cross-platform filesystem watcher integration, resolved-file filtering, parent-directory handling, and reappearance behavior.
5. Add watch orchestration for immediate initial compile/play, immediate stop on the first relevant change, non-fatal runtime recompilation errors, valid-render playback startup, pending-change coalescing, and initial-missing-file failure.
6. Add portable Ctrl-C shutdown coordination and ensure active playback, watcher resources, and control threads are joined/closed.
7. Add unit, application, and integration tests for parsing, debounce, event filtering, playback replacement, errors, reappearance, and shutdown.
8. Update README and relevant usage/examples to document watch mode, the 250 ms debounce, playback-only restriction, invalid-edit behavior, and termination.
9. Run formatting, linting, the full hardware-independent test suite, explicit WAV smoke tests, and a manual playback/watch smoke test where available.

## 6. Completion criteria

The change is complete when:

- `lnc -w FILE` and `lnc --watch FILE` compile and play immediately, then watch the resolved score file.
- `-w` is accepted before or after the input and is mutually exclusive with `-o`.
- The initial input must exist; later removal does not terminate watch mode, and recreation can trigger a new attempt.
- Changes are debounced with a fixed 250 ms quiet period and bursts or in-flight changes coalesce into one latest recompilation.
- The first relevant file change stops playback immediately, before the 250 ms debounce and recompilation; later invalid recompilations or replacement-start failures leave playback stopped while watch mode continues.
- The watcher ignores unrelated files and handles atomic-save-style file replacement where supported.
- Playback is cancellable and watch mode remains responsive while audio is playing.
- Ctrl-C stops playback, closes the watcher, and exits successfully.
- Existing one-shot playback, explicit WAV output, input resolution, rendering semantics, diagnostics, atomic output, and hardware-independent tests remain intact.
- Documentation, formatting, linting, tests, and manual verification are complete.
