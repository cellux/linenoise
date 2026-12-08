# Sequential pattern rendering implementation plan

## 1. Objective

Extend the score language so a score can contain multiple sequential, anonymous patterns instead of mixing every command line into one time-zero buffer.

A pattern is a group of command lines. All commands in one pattern begin concurrently at the pattern's start and are mixed together as they are today. Patterns are rendered in source order. The next pattern begins at the previous pattern's logical end, while the rendering architecture keeps logical duration separate from the actual rendered buffer so future effects can extend a pattern beyond its scheduling point.

Existing pitch, scale, slot, timing, synthesis, validation, WAV, playback, and CLI behavior remains unchanged except where required to introduce pattern boundaries and sequential placement.

## 2. User-visible behavior

### Pattern boundaries

- A blank or whitespace-only line commits the currently open pattern and permits the next pattern or global declarations to begin.
- A comment-only line is ignored and does not commit a pattern.
- Consecutive blank lines act as one separator; they do not create empty patterns or errors.
- A pattern contains one or more command lines. A blank line before the first command, between global declarations, or at the end of the file is harmless.
- Patterns are anonymous, are rendered exactly once, and execute in source order. There is no naming, reuse, or repetition syntax in this milestone.

### Global declarations

Settings and slot definitions remain score-global and persist across pattern boundaries.

- Global settings and slot definitions are allowed before the first pattern and after a pattern has been committed by a blank line.
- A setting or slot definition encountered after the first command of an open pattern is an error; the author must insert a blank line before it.
- A setting or slot definition after a blank separator affects subsequent patterns, and slot redefinitions continue to use the existing mutable global-slot behavior.
- Existing restrictions remain in force: `sr`, `ch`, and `bits` must be declared before the first slot definition or command and only once. Timing and pitch settings that are currently mutable remain mutable, but can change only outside an open pattern under the new structural rule.
- Comments do not change whether a pattern is open.

### Commands and timing

- Every command line in a pattern starts at the pattern's beginning and plays concurrently with the other command lines in that pattern.
- A command's logical duration remains the existing duration: the longest referenced slot-backed sequence in that command, or one step when no slot-backed sequence is referenced.
- A pattern's logical duration is the maximum logical duration of its commands.
- The current `step`, `bpm`, and `sr` determine command step boundaries and sample counts. Because global declarations cannot occur inside a pattern, all commands in a pattern use one stable timing state.
- Pattern boundaries are scheduled from a continuous score-level logical time grid. Track cumulative logical time in seconds and compute each pattern's start/end sample positions as `round(score_time_seconds * sr)`; do not add independently rounded pattern durations. Existing absolute rounded step-boundary behavior remains in force within each command.
- A pattern with no command is ignored. Consecutive separators therefore do not advance time.

### Output placement

- Each pattern is first rendered into a pattern-local buffer from time zero.
- The pattern-local buffer is mixed into the score buffer at the current score position.
- The score's logical time advances by the pattern's exact logical duration in seconds, not by an independently rounded sample count and not necessarily by the length of its rendered buffer.
- In this milestone, patterns have no effects and their rendered buffer ends at their logical duration. The separate placement model is intentional: a future effect may produce a rendered tail beyond the logical duration, and that tail must overlap the following pattern without moving its scheduled start.
- The final render remains one mono floating-point mix plus the existing sample-rate/channel metadata. Existing range validation happens on the completed score mix before output.

Example:

```text
bpm=120 step=1b sr=8
0: 01
: sine pitch=C4+$0 amp=0.25

1: 0123
: sine pitch=G4+$1 amp=0.25
```

The first pattern lasts two steps (8 samples at 8 Hz), the second begins at sample 8 and lasts four steps (16 samples), and the final score contains 24 samples. The two command lines within each pattern overlap; the two patterns do not overlap unless a future effect extends one pattern's rendered tail.

## 3. Proposed architecture

### Preserve pattern boundaries during parsing

The current `score::parse` discards blank lines and comments and returns only individual `Statement` values. Change the parser representation so blank-line boundaries are retained through evaluation, for example by emitting a boundary item or returning explicitly grouped regions. The representation must preserve source line numbers for diagnostics while continuing to ignore comment-only lines.

The structural state machine must distinguish:

1. the pre-pattern/global-declaration region;
2. an open pattern containing commands;
3. the committed-pattern state after a separator, where global declarations or a new pattern may begin.

A command may join an open pattern. A setting or slot may execute only when no pattern is open. A separator commits a non-empty open pattern and resets the open-pattern state; repeated separators have no effect. The parser/evaluator should report the offending source line when a global declaration occurs inside a pattern.

Prefer keeping command parsing and existing statement diagnostics intact while adding the smallest explicit representation necessary for boundaries. Do not interpret comment-only lines as separators.

### Evaluator and pattern-local rendering

Refactor `eval::Evaluator` so command rendering targets a current pattern buffer rather than the final score buffer directly.

Introduce a pattern representation with at least:

- the rendered sample buffer;
- the logical duration in seconds (or an equivalent exact logical step-duration representation);
- enough metadata or invariants to ensure it is placed using the score's fixed sample rate and channel configuration.

Refactor `render_command` to mix each command into the current pattern buffer at local offset zero. Preserve all existing command behavior: per-command slot resolution, scale/root/mode snapshotting, concurrent line mixing, phase continuity within a command, absolute rounded step boundaries, and command-duration calculation.

When a pattern is committed:

1. finalize its logical duration in seconds as the maximum command duration;
2. compute the current score start sample as `round(score_time_seconds * sr)` on the continuous score-level grid;
3. mix its rendered samples into the final score mix at that start sample, resizing the score mix for any rendered tail;
4. advance `score_time_seconds` by the exact logical duration, then compute future boundaries from the cumulative time rather than adding rounded pattern lengths;
5. clear the current pattern buffer.

For this milestone, the rendered pattern length should equal its logical duration, but placement must not rely on that equality. This keeps future effect tails representable without redesigning scheduling.

Global declarations should update evaluator state only when no pattern is open. Commands should use the current global state at the time the pattern is rendered. Since settings and slots cannot occur inside a pattern, a pattern has one stable global context, while slot definitions and mutable settings continue to persist for later patterns.

The final `finish` path should validate the complete score mix exactly as it does today and return the existing `Render` type. Empty scores or scores containing only global declarations continue to produce an empty render unless current behavior requires a more specific error.

### Timing and rounding

Use the existing command sample-count and absolute-boundary calculations inside each pattern. A command's logical duration is `command_steps * step_seconds`; its local rendered length and local step boundaries use the existing round-to-nearest sample calculations. A pattern's logical duration is the maximum logical duration in seconds of its concurrent commands; do not derive it by summing command durations or by using source-line count.

Maintain a continuous score-level logical time in seconds. For a pattern at logical time `t`, place its local buffer at sample `round(t * sr)`, and advance the logical clock to `t + pattern_duration_seconds`. This avoids cumulative drift when a pattern duration is fractional in samples: two successive 1.5-sample patterns end at sample `round(3.0)`, not at `round(1.5) + round(1.5)`. The sample-rate configuration is already fixed before music begins by the existing `sr` rules.

If a later implementation adds effects, it may extend the pattern-local rendered buffer while leaving the logical clock advance unchanged. The current implementation should make the distinction explicit rather than embedding the assumption that rendered length always schedules the next pattern.

## 4. Testing strategy

### Parser and structural tests

Add tests for:

- retaining or exposing blank-line pattern boundaries;
- whitespace-only lines as separators;
- comment-only lines not being separators;
- consecutive blank lines producing one boundary and no empty pattern;
- commands grouped into patterns in source order;
- settings and slots accepted before the first pattern;
- settings and slots accepted after a separator and applied to later patterns;
- settings and slots rejected after a command without an intervening blank line;
- line-numbered diagnostics for structural violations.

### Evaluator and rendering tests

Add focused tests that verify:

- multiple command lines in one pattern still start concurrently and mix at local time zero;
- two one-step patterns are concatenated rather than mixed;
- a later pattern begins at `round(cumulative_logical_time_seconds * sr)`, using one continuous timing grid rather than adding independently rounded pattern lengths;
- a pattern's duration is the maximum command duration, not the sum of command durations;
- a slot-free command contributes one step to the pattern duration;
- a shorter command in a pattern is not used to shorten the pattern;
- slot definitions persist across patterns and redefinitions affect only subsequent commands;
- mutable timing, scale, root, and mode settings between patterns affect later patterns without changing earlier rendered audio;
- existing top-level-only `sr`, `ch`, and `bits` rules remain enforced;
- consecutive blank lines and leading/trailing blank lines do not add time;
- the final mix still performs range validation after all pattern placement;
- the empty/global-only score behavior remains stable.

Use low sample rates and distinct amplitudes or pitches so tests can inspect sample ranges and boundaries without relying on fragile full-waveform comparisons. Keep existing parser, evaluator, scale, WAV, playback, and CLI regression coverage green, updating tests whose old assumption was that all command lines share one global buffer.

### Integration and documentation coverage

Update end-to-end rendering tests and examples to include at least two sequential patterns. Update comments and README examples that currently describe every command as starting at time zero across the entire score. Verify both explicit WAV output and hardware-independent render behavior; no audio device is required for the new tests.

## 5. Implementation sequence

1. Define the boundary-preserving score representation and update parser tests for blank, whitespace-only, comment-only, and consecutive lines.
2. Add structural validation/state handling so global declarations are legal only before a pattern or after a committed separator, while commands are grouped into open patterns.
3. Introduce a pattern-local render buffer and explicit logical-duration field, and refactor command mixing to target that buffer.
4. Implement pattern commit and score-cursor placement, including resizing/mixing the final score buffer and advancing by logical duration.
5. Preserve and test global slot/settings behavior across patterns, including existing `sr`/`ch`/`bits` restrictions and line diagnostics.
6. Update evaluator, integration, and example tests for concurrent commands within patterns and sequential patterns between blank lines.
7. Update README and relevant example comments to document blank-line separators, global declaration placement, concurrency within patterns, and logical duration.
8. Run formatting, linting, unit tests, integration tests, and explicit WAV smoke tests.

## 6. Completion criteria

The change is complete when:

- Blank or whitespace-only lines separate patterns, while comment-only lines do not.
- Consecutive blank lines do not create empty patterns or advance time.
- Commands in one pattern start concurrently and are mixed together.
- Patterns render in source order and begin at cumulative logical-duration boundaries.
- Pattern duration is the maximum existing command duration, including the one-step rule for slot-free commands.
- Global settings and slots persist across patterns, and declarations inside an open pattern fail clearly.
- Existing top-level-only output settings and all existing score/render semantics remain intact.
- Pattern placement has separate logical-duration and rendered-buffer concepts for future effect tails.
- The final output remains correctly validated and written/played through the existing output paths.
- Automated tests cover the new structure without requiring audio hardware, and formatting, linting, and the full test suite pass.
