# Note voices, envelopes, slides, and modulation

## 1. Objective

Change sine synthesis from one continuously modified oscillator per command line to a note/voice model. Each note event may create an independent voice with its own oscillator phase and lifecycle. Voices may overlap, while `tie` lets successive notes update one existing voice without restarting its phase or envelope.

Add a generic time-varying source model, initially exposed through `adsr` envelopes and configurable slides. Sources share a namespace and can be consumed by modulatable builtin parameters, initially `pitch` and `amp`. Preserve the existing score language, patterns, selections, output behavior, playback, watch mode, dynamic variable scopes, and hardware-independent testing except where required by the new note timing and synthesis semantics.

Also add trailing-backslash line continuation so long commands and assignments can span physical source lines.

## 2. Terminology and core model

- A **note** is a score event at an onset. It contains per-note values such as pitch, amplitude, onset `step`, lifecycle/release `dur`, and `tie`.
- A **voice** is the runtime oscillator and modulation state created by an untied note.
- An untied note creates a new voice whose oscillator phase starts at zero.
- A tied note does not create a voice. It updates the voice created by the preceding note in the same tie group at the tied note's onset.
- Multiple voices can render concurrently and may overlap after later notes begin.
- Each command's natural logical duration is the sum of its per-note onset intervals (`step_0 + ... + step_(N-1)`), not the sum of `dur` values. A pattern's logical duration is the maximum natural logical duration of its commands.
- A pattern's logical duration is separate from its rendered length. Voice release tails may extend the rendered pattern buffer and overlap the next pattern, while the next pattern still begins at the cumulative logical timeline.
- Pattern filling cycles shorter commands only through the pattern's logical end, never through a release tail.
- Ties across pattern boundaries are not part of this milestone.

## 3. User-visible timing and note behavior

### Onset spacing

`step` is an absolute duration controlling the interval from one note onset to the next. It may be assigned locally on a sine command and evaluated per note. The existing global `step` remains the default. For example:

```text
step=$step*&stepsizes
```

uses the inherited/global step and a per-note sequence of base-36 numeric factors. A sequence referenced by `step` contributes to command note count under the existing cycling/holding rules. Onsets are placed at cumulative absolute step durations with checked sample-index conversion and the established rounding model.

A command with `N` notes has logical duration equal to the sum of its `N` step values. The final note begins at the cumulative sum before its own step interval; the final step interval still defines the command's logical end and the pattern scheduling boundary.

### Typed duration expressions

`step` and `dur` are absolute duration values using `b` or `s` units. Duration expressions support typed operations:

- duration `*` number and number `*` duration produce a duration;
- duration `/` number produces a duration;
- duration `+` or `-` duration produces a duration;
- duration `*` duration and number `/` duration are invalid.

Beat values are converted using the command's current `bpm`, so expressions may explicitly derive the old multiplier behavior, for example `dur=$step*MULTIPLIER`. A missing `dur` uses a dynamic `$step` default and therefore follows per-note step values, including command-local step expressions.

### Note lifecycle

`dur` is repurposed from a step multiplier to an absolute duration value. It controls the time from a note onset to its release trigger. If omitted, `dur` defaults to the effective per-note `step` duration.

For an untied note with scalar `amp` and no envelope source, the voice holds constant amplitude until `dur`, then stops abruptly. An envelope source replaces this abrupt stop with its envelope behavior.

Notes may overlap whenever a voice remains active after a later note onset.

### Ties

`tie` is a per-note base-36 value, including sequence-slot references. Base-36 `0` means inactive; every other base-36 value means active. `.` is invalid for `tie`, because tie is boolean base-36 data rather than a rest-capable parameter. It defaults to inactive and contributes to command note count when sequence-backed.

- `tie=0` creates a new voice, except that an untied rest creates no voice.
- `tie=1` or any other nonzero value continues the preceding voice in the same command's note stream.
- A tied first note is an error. A tied note immediately following an untied rest is also an error because no voice was created by the preceding note.
- Tied notes update the active voice's scalar controls at their onset without resetting phase or the voice's envelope.
- A tie group releases at the onset of its final note plus that final note's `dur`; earlier tied-note `dur` values are ignored.
- The first note of each voice establishes whether each modulatable parameter is source-driven or scalar. A tied note cannot replace that source graph, but may update scalar controls referenced by it. If the first note is scalar, tied notes may change the scalar value.

For rest-capable parameters, a tied rest means “reuse the preceding value for this parameter.” Thus a tied pitch rest preserves the previous pitch while other scalar controls may still change. An untied rest is only a no-trigger event: it does not terminate any already-active overlapping voice. The next `tie=1` after an untied rest is invalid.

Example:

```text
bpm=120
step=0.25s
sr=48000
ch=2

melody: 02468
stepsizes: 11111
ties: 01101

: sine pitch=C4+&melody \
       step=$step*&stepsizes \
       dur=0.3s \
       tie=&ties \
       amp=0.4
```

The five onsets are 0.00, 0.25, 0.50, 0.75, and 1.00 seconds. Notes 1-3 form one voice and notes 4-5 form another; pitch changes occur at tied boundaries, while each voice's phase starts only once.

## 4. Time-varying sources

### Source namespace and declarations

Time-varying sources share a namespace distinct from variables and ordinary sequence slots:

- `$name` refers to a variable.
- `&name` refers to an ordinary sequence slot.
- `~name` refers to a time-varying source.

Source declarations retain the existing `name: ...` form. A colon definition remains an ordinary sequence slot when its complete value is valid slot data. If its first token is a recognized constructor, it becomes a source declaration; a spaced colon definition with an unknown constructor is an error. The initial constructors are `adsr` and `slide`:

```text
levels: 0123       # ordinary sequence slot, referenced as &levels
env: adsr attack=0.01s:lin decay=0.1s:exp sustain=0.7 release=0.2s:exp
slide: slide dur=0.1s:lin
```

Ordinary slots and sources may share a name because they are separate namespaces. Source references do not use command prefixes; command prefixes continue to apply only to `&` slot lookup. Source constructor expressions are deferred and resolved dynamically in the current command scope when the command is prepared. Each voice receives independent source state; using one source definition for multiple voices does not share envelope phase or lifecycle state.

Because selections render after command preparation, preparation captures a source recipe with the dynamic scope and resolved constructor expressions. Synthesis then instantiates independent source state from that recipe for each voice.

The runtime represents sources as typed values and uses builtin registry/coercion metadata to convert a source's sampled output to the consuming parameter's target type and units. Registry metadata marks `pitch` and `amp` as modulatable. The first version accepts sources only for `pitch` and `amp`; `degree`, `transpose`, `dur`, and `step` remain ordinary per-note values.

Envelope arithmetic is deferred except for source scaling by scalar expressions, for example:

```text
amp=~env*$modamount
```

This keeps the source graph established by the first note while allowing tied notes to update `modamount` or other scalar controls at step boundaries. Envelope-envelope arithmetic is not part of this milestone.

### Generic envelope model

Introduce a generic internal `Envelope` representation consisting of timed segments/control points and a curve descriptor for each segment. The first version exposes it only through the `adsr` constructor. Curves are represented as an extensible type internally, with concise initial names `lin` and `exp`; the representation may later accept shape parameters without redesign.

`exp` is an endpoint-safe ease-out curve with a fixed initial shape parameter `k=5`:

```text
p(t) = (1 - e^(-5t)) / (1 - e^(-5))
value(t) = start + (end - start) * p(t)
```

It reaches exact endpoints, including zero, and does not require nonzero endpoints. Future optional shape parameters may be added later.

The `adsr` constructor requires all four parameters:

```text
f: adsr attack=0.01s:lin decay=0.1s:exp sustain=0.7 release=0.2s:exp
```

- `attack`, `decay`, and `release` are duration expressions.
- `sustain` is a finite level.
- A duration may carry a curve modifier as `DURATION:CURVE`; the suffix is optional and defaults to `lin`.
- The generated shape is `0 -> 1` during attack, `1 -> sustain` during decay, sustain until release, and `sustain -> 0` during release.
- `dur` closes the gate and starts release. If it occurs during attack or decay, release begins immediately from the current envelope value rather than waiting for those phases to finish.
- Envelope evaluation is relative to each voice's lifecycle and extends through release. Release tails may extend past pattern logical duration.

### Slides

A slide source contains an absolute duration and an optional curve modifier using the same value syntax:

```text
s: slide dur=0.1s:lin
```

The default curve is `lin`. A slide is applied as a value-level source modifier:

```text
pitch=~s<C4
pitch=~s>C4
amp=~s>0.5
pitch=~s<(&pitch+8)
```

- `~s<target` is an arriving slide: on a tied note, it begins before the target note's onset and reaches the target exactly at that onset.
- `~s>target` is a departing slide: on a tied note, it begins at the target note's onset and reaches the target after the configured duration.
- The target is an ordinary scalar expression in the consuming parameter's type. Parentheses delimit compound targets. A target cannot contain another time-varying source in this milestone.
- On the first note of each voice, either slide direction resolves directly to its target with no slide. This makes a command such as `pitch=~s<C4` usable for a multi-note stream.
- On an untied note after the first, a slide also resolves directly to its target; slides interpolate only updates within a tie group and never retroactively modify a preceding independent voice.
- A slide source is therefore meaningful for a tied update. A tied rest holds the preceding target and does not start a new slide.
- A tied arriving slide must fit between the preceding note onset and the current onset. A tied departing slide must finish before the next note onset, or, for the final note in the voice, before that voice's release trigger. Violations are compilation errors.
- Source-bearing slide expressions are established on the first note of a voice; tied notes update scalar target/control expressions rather than replacing the source.

## 5. Line continuation

A trailing unescaped backslash joins the following physical source line into the same logical line. The backslash and physical newline are replaced with one space, allowing long commands and assignments to be formatted across lines. Continuation is processed before ordinary statement parsing, so source line tracking retains the physical line range and diagnostics identify the relevant source location. A trailing backslash at end-of-file is an error.

Line continuation must not accidentally turn a comment-only line into a separator. Logical-line parsing should preserve the existing distinction between blank lines, comment-only lines, and pattern boundaries.

## 6. Existing behavior to preserve and migration

- Dynamic global bindings, command-local pre-binding scope capture, typed builtin coercion, and evaluation backtraces remain in force.
- Existing sequence slots, lowercase base-36 contents, cycling/holding, and separate `&` slot references remain in force.
- `scale`, `root`, `mode`, `pitch`, `degree`, and scalar `amp` semantics remain unchanged except for note-level voice rendering and modulatable `pitch`/`amp` integration.
- Patterns, selections, pattern fill, WAV output, playback, atomic replacement, and watch mode remain unchanged except that rendered pattern buffers may contain voice tails.
- Phase starts at zero for every newly created voice. Tied notes preserve the active voice's phase.
- Every existing fixture and example using multiplier-style `dur` must be migrated to explicit unit-aware duration expressions, such as `dur=$step/2` or `dur=0.25s`.
- Normal automated tests remain hardware-independent.

## 7. Proposed architecture

### Parser and logical lines

1. Add physical-to-logical line folding for trailing-backslash continuation before statement parsing, preserving physical source locations and rejecting dangling continuations.
2. Extend colon definitions so recognized `adsr` and `slide` constructors produce source declarations while ordinary valid base-36 values remain sequence slots; keep source and slot maps separate.
3. Parse duration-with-curve values such as `0.1s:exp` into a reusable duration/curve representation.
4. Extend expression parsing with `~NAME` source references and `<`/`>` slide applications whose right-hand target is a scalar expression, including parenthesized expressions.
5. Keep source constructors deferred until command preparation, then capture source recipes with the current dynamic command scope.

### Typed values and builtin metadata

1. Add typed duration expressions and unit-aware arithmetic. Change `dur` from a numeric multiplier to a duration builtin whose omitted value dynamically follows `step`.
2. Add typed source values (`Envelope`, `Slide`, and a common time-varying source abstraction) to the expression/value model.
3. Extend builtin registry metadata with modulatable capability and expected source/sample type; mark `pitch` and `amp` modulatable.
4. Coerce sampled source values at evaluation time to the consuming builtin's type and units. Reject source use for non-modulatable builtins.
5. Support source-scalar multiplication needed for expressions such as `~env*$modamount`; reject source-source arithmetic for now.

### Note preparation and voice scheduling

1. Replace fixed command note preparation with note events containing cumulative onset boundaries, absolute `dur` values, tie state, scalar controls, source recipes, and rest/hold information.
2. Include `step`, `dur`, and `tie` sequence dependencies, plus dependencies inside source targets and scalar controls, in command note count while preserving existing cycling/holding rules.
3. Validate positive finite step and duration values and checked cumulative onset sample indices. Compute command logical duration as the sum of all note step values.
4. Resolve note events into tie groups. Validate first-note ties, ties after untied rests, source placement, slide interval constraints, and rest-as-previous-value behavior for tied notes.
5. Compute each pattern's logical duration as the maximum command schedule duration. Fill shorter commands only until that logical end; do not generate fill notes solely to cover release tails.
6. Preserve source recipes and command scopes sufficiently for selected rendering and pre-selection validation without instantiating discarded voices.

### Voice renderer

1. Create a voice at each untied non-rest note onset with phase zero and a source graph captured from that voice's first note.
2. At tied onsets, update the active voice's scalar controls without restarting its phase or envelope. A tied rest holds the preceding value for the rest-capable parameter while other scalar controls may update.
3. Treat untied rests as no-trigger events that leave already-active voices untouched; reject a following tied event because there is no immediately preceding voice.
4. Render all active voices sample by sample, summing their contributions into the pattern buffer. Each voice uses its own pitch, amplitude, source state, gate/release timing, and phase.
5. Apply scalar amplitude and envelope output multiplicatively. Apply pitch sources in the consuming pitch representation and convert to frequency as required.
6. Start release at the final note's onset plus its `dur`; stop a scalar-amplitude voice abruptly or render an envelope release tail.
7. Preserve range validation after all voices and tails have been mixed.

### Pattern and output integration

Use the existing pattern-local rendered buffer and logical-duration split. A pattern's logical end remains based on the sum of scheduled step intervals, while the rendered buffer grows to include voices whose release extends beyond that end. Sequential placement continues to use cumulative logical time, allowing a previous pattern's tail to overlap later pattern audio. Selection and watch mode continue to compile/render through the existing application boundary.

## 8. Testing strategy

### Parser and expression tests

- Physical line continuation joins lines with one space and supports multiline commands and assignments.
- Dangling continuation at end-of-file fails with a source diagnostic.
- Continued lines preserve useful physical line information.
- Comment-only lines and blank-line pattern boundaries retain their existing semantics.
- Source references use `~`; ordinary slots use `&`; variables use `$`; same names can coexist.
- Source declarations classify valid ordinary slot values versus recognized constructors and reject unknown spaced constructors.
- Duration expressions support typed arithmetic and dynamic `dur := step` defaults.
- Duration curve suffixes parse with `lin`/`exp`, default correctly, and reject unknown curves.
- Parenthesized slide targets such as `~s<(&pitch+8)` parse correctly.

### Envelope and curve tests

- `adsr` requires attack, decay, sustain, and release.
- Duration expressions and sustain values resolve through dynamic command scope.
- Attack, decay, sustain, release values and exact segment endpoints are correct.
- `lin` and the `k=5` endpoint-safe ease-out `exp` curve produce expected values, including zero endpoints.
- Release begins immediately from the current value when `dur` interrupts attack or decay.
- Independent voices using one envelope source have independent lifecycle state.
- Envelope scaling by scalars works; source-source arithmetic is rejected.
- Scalar amplitude without an envelope is held until `dur` and then stops abruptly.

### Step, duration, tie, rest, and voice tests

- `step` is absolute onset spacing and supports per-note sequence expressions.
- `dur` is absolute, defaults dynamically to the effective per-note `step`, and no longer acts as onset spacing.
- Command logical duration is the sum of per-note step values; pattern duration is the maximum command schedule duration.
- Step, duration, tie, pitch, and amp sequences determine note count and retain cycling/holding semantics.
- Untied notes create phase-zero voices and overlap correctly.
- Tied notes preserve phase and envelope state while applying boundary updates.
- Base-36 tie values treat only `0` as false; all other base-36 values are true, and `.` is invalid.
- A tied first note fails, as does a tie immediately after an untied rest.
- An untied rest triggers no voice and leaves older overlapping voices untouched.
- A tied rest holds the preceding rest-capable parameter while scalar controls may still update.
- Tie groups release using the final tied note's onset and `dur`; earlier tied durations are ignored.
- Source-bearing parameters are fixed on each voice's first note; tied scalar control updates work.
- Pattern fill stops at logical end rather than release-tail end.
- Voice tails extend pattern buffers and overlap following patterns without moving logical placement.
- Existing scale, pitch, render, range-validation, selection, WAV, playback, and watch behavior remains covered.

### Slide tests

- The first note of each voice uses a slide target directly with no slide.
- Slides on later untied notes also resolve directly and do not modify an earlier independent voice.
- Tied `~s<C4` reaches its target exactly at the current onset.
- Tied `~s>C4` begins at the current onset and reaches its target within its duration.
- Compound scalar targets such as `~s<(&pitch+8)` work.
- Arriving slides cannot begin before the preceding onset.
- Departing slides cannot cross the next onset or final voice release trigger.
- Tied scalar target/control updates affect the established slide source without replacing it.
- Slides work for both initially supported modulatable parameters, `pitch` and `amp`, with type coercion.

### Integration and regression tests

- Migrate every existing multiplier-style `dur` fixture and example to explicit unit-aware syntax.
- Add examples covering independent overlapping notes, tie sequences, tied rests, ADSR sources, scalar modulation controls, slide arrival/departure, and multiline commands.
- Add CLI/WAV tests for changed note timing, overlapping voices, release tails, and atomic destination protection on compile/render failure.
- Verify selected intervals and watch-mode recompilation preserve source and voice semantics.
- Keep playback tests hardware-independent and retain manual playback smoke tests where available.
- Run formatting, linting, unit tests, integration tests, and all existing regression suites.

## 9. Implementation sequence

1. Add logical-line continuation and source-location handling.
2. Add typed duration expressions, dynamic `dur := step` defaults, and curve-bearing duration values with the extensible `Curve` representation.
3. Add source declarations, separate source/slot namespaces, deferred dynamic-scope source recipes, and typed source references/coercion.
4. Implement generic envelope representation and the required `adsr` constructor with `lin` and fixed `k=5` `exp` easing.
5. Repurpose `dur` to absolute lifecycle duration, add per-note absolute `step`, and extend note-count, onset-boundary, and logical-duration preparation.
6. Add tie parsing, tie-group resolution, rest/hold rules, source-placement rules, and the note/voice intermediate representation.
7. Implement independent voice rendering, phase reset/continuation, abrupt scalar termination, ADSR release tails, and pattern-tail integration/fill limits.
8. Implement slide sources, first-note/untied direct-target behavior, tied arrival/departure timing, target expressions, and interval validation.
9. Integrate modulatable builtin metadata and scalar source modulation for `pitch` and `amp`.
10. Migrate old `dur` fixtures, add examples and CLI/regression tests, update documentation, and run formatting/linting/manual smoke checks.

## 10. Completion criteria

The milestone is complete when:

- Notes create independent phase-zero voices; voices overlap and tied notes update an existing voice.
- `step` controls absolute onset spacing and `dur` controls absolute release timing, dynamically defaulting to `step`.
- Command and pattern logical durations are based on cumulative onset steps, while release tails affect rendered length only.
- Tie sequences use base-36 truthiness, reject `.`, implement final tied-note duration semantics, and handle tied/untied rests as specified.
- ADSR envelopes are dynamically scoped, independently evaluated per voice, support `lin` and fixed-`k=5` endpoint-safe `exp` curves, and produce release tails.
- Source references use `~`, ordinary slots use `&`, and variables use `$`; source and ordinary-slot names may coexist.
- `pitch` and `amp` are marked modulatable in builtin metadata and accept scalar-scaled sources; unsupported source arithmetic and source graph changes within voices are diagnosed.
- Slides support `~source<target` and `~source>target`, including parenthesized scalar targets, with direct first-note/untied behavior and bounded tied transitions.
- Pattern filling stops at logical end, and pattern tails may overlap subsequent patterns without moving their logical placement.
- Backslash line continuation supports multiline commands/assignments and rejects dangling continuations.
- Existing patterns, selections, rendering, WAV, playback, watch mode, atomic output, diagnostics, formatting, linting, and hardware-independent tests remain correct after migrating old `dur` syntax.
