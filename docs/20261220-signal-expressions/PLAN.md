# Sigil-Prefixed Definitions and General Signal Expressions

## 1. Objective

Make two focused language and synthesis improvements that clean up colon declarations for future modular blocks and unlock general modulation arithmetic:

1. **Sigil-prefixed colon definitions**: require `&NAME:` for sequence slot definitions and `~NAME:` for time-varying source definitions, rejecting bare `NAME:` definitions (reserving bare `name:` for future user-defined instrument/effect blocks). `NAME=VALUE` settings and variable assignments stay un-sigiled.
2. **General signal expressions**: allow time-varying sources (`~env`, `~slide<target`, `~slide>target`) to participate in full arithmetic expressions (`+`, `-`, `*`, `/`, unary `+`/`-`, parentheses) alongside scalars, slots (`&`), and—within `pitch`—note-name literals. Promote `transpose` to a modulatable parameter alongside `pitch` and `amp`, and simplify explicit `pitch` expressions to evaluate directly as MIDI values.

Preserve existing patterns, selections, voice/tie semantics, pattern filling, output validation, WAV export, audio playback, watch mode, dynamic variable scopes, and line continuations except where explicitly changed below.

## 2. Sigil-Prefixed Colon Definitions

### Syntax

| Form | Meaning | Example |
|---|---|---|
| `&NAME: VALUE` | Sequence slot definition | `&melody: 0247\|` |
| `~NAME: CTOR ARGS...` | Time-varying source definition | `~env: adsr attack=0.05s:lin decay=0.1s:exp sustain=0.6 release=0.2s:exp` |
| `NAME=VALUE ...` | Global settings / variable assignments (unchanged) | `bpm=120 tempo=90` |
| `:[PREFIX] CMD ...` | Command line (unchanged) | `: sine pitch=C4+&melody amp=~env` |
| `NAME: ...` / `NAME:` | **Syntax error** (reserved for future block syntax) | `0: 0123` (error), `pad:` (error) |

### Parsing and Validation Rules

Line classification in `src/score.rs` (after trailing-backslash line folding, trimming, blank-line check, `#` comment check, and `/` / `.` selection-marker checks) operates as follows:

1. **Command**: a line starting with `:` is parsed as `Statement::Command` (unchanged).
2. **Slot definition (`&NAME: VALUE`)**: a line starting with `&` that contains a `:` before any `=` (or contains no `=`) is parsed as `Statement::Slot`:
   - `NAME` is the slice between `&` and `:` with no surrounding whitespace allowed; `NAME` must satisfy `is_identifier` (`[A-Za-z0-9_]+`, non-empty).
   - `VALUE` is the trimmed remainder after `:`. (Slot content validation continues to happen when the slot is consumed by a parameter, matching existing behavior—e.g. empty or invalid characters fail at consumption with the parameter's or slot's error.)
3. **Source definition (`~NAME: VALUE`)**: a line starting with `~` that contains a `:` before any `=` (or contains no `=`) is parsed as `Statement::Source`:
   - `NAME` is the slice between `~` and `:` with no surrounding whitespace allowed; `NAME` must satisfy `is_identifier`.
   - `VALUE` is the trimmed remainder after `:`.
   - Its first whitespace-separated token must be a recognized source constructor (`adsr` or `slide`). An empty body or an unknown constructor is rejected immediately at parse time on that line.
4. **Bare colon definition (`NAME: ...` or `NAME:`)**: any other line containing `:` where `=` is absent or appears *after* `:` is rejected at parse time with a clear diagnostic explaining that slots use `&name:` and sources use `~name:`.
   - Note: settings lines whose *values* contain colons (such as `seg=0.1s:lin` or `a=1 b=0.2s:exp`) have `=` before `:` and therefore continue to parse as `Statement::Settings`.
5. **Settings / variables**: all other non-empty lines parse as `Statement::Settings` (`NAME=VALUE ...`, unchanged).

### Scoping and Namespace Rules (Unchanged)

- Slots (`&`), sources (`~`), and variables (`$`) remain three distinct namespaces, so `&x`, `~x`, and `$x` may coexist in the same score.
- Slot and source definitions are global only and must appear before a pattern or after a blank line (never inside an open pattern).
- Output settings (`sr`, `ch`, `bits`) remain disallowed after the first slot definition, source definition, or command (`seen_music`).
- Command prefixes (`:123 sine ...`) continue to apply only to `&` slot references, never to `~` source references or `$` variables.

## 3. General Signal Expressions

### Modulatable Parameters

In `src/builtin.rs`, the `modulatable` flag is `true` for:

- `pitch` (`LocalOnly`, `ValueType::Pitch`, `modulatable: true`)
- `amp` (`GlobalOrLocal`, `ValueType::Number`, `modulatable: true`)
- `transpose` (`GlobalOrLocal`, `ValueType::Number`, `modulatable: true`) — **newly modulatable**

All other builtins (`bpm`, `step`, `sr`, `ch`, `bits`, `scale`, `root`, `mode`, `degree`, `dur`, `tie`) remain `modulatable: false`. Any `~` reference in a non-modulatable parameter, or inside a slide target, or inside a source constructor argument (`adsr`/`slide`), is rejected as a compile error.

### Expression Grammar and Precedence

After textual `$NAME` variable expansion, a modulatable parameter value is either:
- `.` (for `pitch` and `transpose` only): a constant rest (`SignalParam::Rest`). For `amp`, a standalone `.` remains an error.
- Or a signal expression governed by the following grammar (lowest to highest precedence):

```text
expr       := term ( ('+' | '-') term )*
term       := unary ( ('*' | '/') unary )*
unary      := ('+' | '-') unary | primary
primary    := '(' expr ')'
            | number
            | note_literal        # pitch context only
            | '&' ident           # slot reference
            | '~' ident slide_op? # source reference (envelope or slide)

slide_op   := ('<' | '>') slide_target
slide_target := ('+' | '-') slide_target | scalar_primary
scalar_primary := '(' scalar_expr ')'
                | number
                | note_literal    # pitch context only
                | '&' ident
```

Where `scalar_expr` has the exact same arithmetic rules as `expr` (`+`, `-`, `*`, `/`, unary `+`/`-`, `(...)`, numbers, `&ident`, and `note_literal` in `pitch` context), **except** that `~` source references are forbidden inside `slide_target` / `scalar_expr`.

#### Precedence and Slide Binding Examples

Because `slide_op` binds tightly at the `primary`/`unary` level:

- `~glide<C4` → slide arriving at `60`
- `~glide<(C4+&0)` → slide arriving at `60 + &0`
- `~glide<(C4+&0)+~env*2` → `(slide arriving at 60 + &0) + (~env * 2)`
- `C4+~glide<&0` → `60 + (slide arriving at &0)`
- `~glide<-5` → slide arriving at `-5`
- `~glide<(1/2)` → slide arriving at `0.5`
- `~glide<1/2` → `(slide arriving at 1) / 2` (tight binding; compound targets require parens)
- `~glide<C4+&0` → `(slide arriving at C4) + &0` (compound targets must be parenthesized as `~glide<(C4+&0)` or written `C4+~glide<&0`)
- `~glide<~env` or `~glide<(C4+~env)` → **compile error** (no `~` sources inside a slide target)
- `~env<C4` where `~env` is an `adsr` → **compile error** (envelope used with slide operator)
- `~glide` without `<` or `>` where `~glide` is a `slide` → **compile error** (slide used without direction/target)
- `amp=~e1*~e2`, `amp=(1-~e1)*0.5`, `amp=0.1+~e1*0.4`, `amp=~e1+~e2` → all valid

### Note Literals and Direct MIDI Evaluation in `pitch`

- In `pitch` context (both at top level and inside `pitch` slide targets), note literals are recognized as primary atoms anywhere in the expression.
- Note-literal spelling preserves existing rules: case-insensitive letter `A`–`G`, optional accidental `#` / `b` / `B`, optional `-` separator alias (`C-4` equals `C4`), followed by one or more ASCII digits for the octave (`(octave + 1) * 12 + pitch_class`).
  - `C4-1` parses as `note(C4) - 1 = 59.0` (the `-` follows the octave digits, so it is binary subtraction).
  - A letter `A`–`G` not followed by a valid note spelling (e.g. `C` or `C#` without octave) is an error.
  - Note literals are **only** recognized in `pitch` expressions (and `root`); letters in `amp` or `transpose` expressions remain syntax errors.
- **Direct MIDI evaluation**: an explicit `pitch=...` expression evaluates directly to a MIDI note value with **no implicit `+A4` (`+69`) offset**.
  - `pitch=C4` → `60`
  - `pitch=C4+&0` → `60 + &0`
  - `pitch=60` → `60`
  - `pitch=60.5` → `60.5`
  - `pitch=&0` → `0..35` (explicit `A4+&0` produces `69 + &0`)
  - `pitch=C4+~env*12` → `60 + ~env * 12`
  - `pitch=~env*12+C4` → `~env * 12 + 60`
  - `pitch=C4+~glide<&0` → `60 + slide(&0)`
- **Omitted `pitch`**: when neither `pitch` nor `degree` is specified on a command, `pitch` continues to default to `A4` (`69.0`).
- **`root`**: unchanged (`parse_root` still requires a single complete note name or unsigned MIDI integer).

### Slot Interpretation Inside Signal Expressions

Every `&NAME` slot reference inside a parameter's signal expression (including inside slide targets and arithmetic with envelopes) is interpreted using that consuming parameter's `SeqKind`:

- `pitch`: `SeqKind::Pitch` (base-36 `0..35`, `.` is rest `None`).
- `transpose`: `SeqKind::Transpose` (base-36 `0..35`, `.` is rest `None`).
- `amp`: `SeqKind::Amp` (base-36 `0..z` mapped to `0.0..=1.0`, `.` is `0.0`).
  - Note: this replaces the previous `scale_map` (which mapped `~env*&slot` with `SeqKind::Duration`) so `amp=~env*&levels` consistently interprets `&levels` as `0.0..=1.0` amplitudes, matching `amp=&levels`.

All slots referenced anywhere in `pitch`, `degree`, `transpose`, `amp`, `step`, `dur`, and `tie` (including inside slide targets and nested subexpressions) contribute to the command's natural `note_count`.

### Pitch + Transpose Combination

- `transpose` is **always** added to the effective pitch—whether pitch comes from `pitch=...` (scalar or modulated), `degree=...`, or the omitted `A4` default:
  `effective_midi(t) = (base_pitch(t) + transpose(t)).clamp(0.0, 127.0)`
- Because `transpose` is modulatable (`GlobalOrLocal`), commands using `degree` can now apply pitch envelopes, slides, or LFO-style modulation via `transpose` (e.g. `: sine degree=&0 transpose=~env*12`).
- `pitch` and `degree` remain mutually exclusive.

### Rest Behavior

Existing untied/tied rest semantics are preserved, with `pitch` and `transpose` holding independently on tied rests:

- **Untied step (`tie == 0`)**:
  - A step is a rest (starts no voice; does not stop already-sounding voices) if any of the following holds:
    - `pitch` is `SignalParam::Rest` (`.`), or any `&slot` referenced anywhere in `pitch` resolves to `.` (`None`) on that step;
    - `degree` is `StepExpr::Rest`, or any `&slot` in `degree` resolves to `.` on that step;
    - `transpose` is `SignalParam::Rest`, or any `&slot` referenced anywhere in `transpose` resolves to `.` on that step.
  - Note: a `pitch` or `transpose` expression with no slots (e.g. `pitch=~env*12` or `transpose=~env*12`) is never a rest.
- **Tied step (`tie != 0`)**:
  - A tied first note or a tied note immediately following an untied rest remains an error.
  - For each voice parameter independently (`pitch`, `degree`, `transpose`):
    - If that parameter has a rest on the tied step (literal `.` or any `&slot` in that parameter resolving to `.`), all `&slot` breakpoints and `~slide` targets belonging to **that parameter** skip the tied step and hold their preceding values, while any `~adsr` envelopes inside that parameter continue running uninterrupted.
    - The other parameters still update normally on that tied step (e.g., a tied rest in `transpose` holds `transpose`'s previous scalar/slide values without suppressing a new `pitch` or `degree` on that step).
  - For `amp`: `.` in a slot evaluates to `0.0` (not a rest), unchanged.

### Slides Inside General Expressions

- Each `~slide<target` / `~slide>target` AST node inside a signal expression is an independent slide instance within the voice.
- For each `Slide` node in a tie group:
  - Its scalar/slot `target` expression is evaluated per note in the parameter's `SeqKind`. (If the containing parameter has a tied rest on step `i`, that step supplies `None` to the slide track so it holds the previous target.)
  - On the first note of a voice (and on any untied note), the slide resolves directly to its first target with no interpolation.
  - On subsequent tied notes, existing interval bounds apply identically:
    - Arriving (`<`): `note.onset_seconds - slide.duration >= previous_onset - 1e-9` (otherwise error: `"an arriving slide does not fit before its onset"`).
    - Departing (`>`): `note.onset_seconds + slide.duration <= limit + 1e-9`, where `limit` is the next note's onset or `gate_seconds` on the final note (otherwise error: `"a departing slide crosses the next onset"`).
  - Slide duration must remain finite and strictly positive.
  - After `gate_sample` (during any amp release tail), a slide holds its final target value.

### Voice Lifetime (`voice.end`)

- Collect all `EnvelopeRecipe` nodes referenced anywhere in the command's `amp` signal expression.
- If `amp` references **no** `adsr` envelopes (only scalars, slots, and/or slides): `voice.end = to_sample_index(gate_seconds * sr)`.
- If `amp` references **one or more** `adsr` envelopes:
  `max_release = max(recipe.release for recipe in amp_envelopes)`
  `voice.end = to_sample_index((gate_seconds + max_release) * sr)`.
- Envelopes in `pitch` or `transpose` do **not** extend `voice.end` on their own, but continue evaluating through `voice.end` whenever `amp` extends the voice's lifetime.
- `voice.end` is clamped below by `voice.start` (`end.max(start)`), matching existing behavior.

### Runtime Arithmetic Validation (Division by Zero and Non-Finite Results)

- **Compile/materialization time**:
  - Pure scalar/slot subexpressions (including slide targets and scalar expressions evaluated per note) continue to reject division by zero (`denom == 0.0`) and non-finite results during `materialize`, even on zero-sample steps or outside a selection.
- **Per-sample synthesis time**:
  - Every `Div` node in a `SignalTrack` checks `if denom == 0.0` at every rendered sample and returns `Error::at(voice.line, "division by zero")`.
  - After evaluating a voice's `pitch` (before clamping), `transpose`, and `amp` at each rendered sample, non-finite values (`NaN`, `±inf`) fail with `Error::at(voice.line, ...)` (e.g., `"pitch produced an invalid MIDI value"` / `"amp produced a non-finite value"`).
  - Clipping validation (`[-1.0, 1.0]` on the summed mix) continues unchanged in `finish()`.

## 4. Architecture and Module Changes

### `src/score.rs`
- Update line parsing to dispatch `&NAME: VALUE` -> `Statement::Slot`, `~NAME: VALUE` -> `Statement::Source` (validating that `VALUE` begins with a recognized constructor in `SOURCE_CONSTRUCTORS`), and reject bare `NAME: ...` / `NAME:` with a clear error message.
- Keep `Statement::Settings` and `Statement::Command` unchanged.
- Update `score.rs` unit tests to use `&name:` / `~name:` and add tests for bare colon rejection, empty names (`&:`, `~:`), unknown constructors (`~x: foo`), and settings values containing colons (`a=0.1s:lin`).

### `src/builtin.rs`
- Change `transpose`'s `modulatable` field from `false` to `true`.
- Update `builtin.rs` unit tests accordingly.

### `src/expr.rs` and `src/params.rs`
- Keep `expr::Expr` and `expr::parse_expr` for scalar/slot-only arithmetic (`degree`, `dur`/`step` numeric factors, `tie`, `adsr` sustain, etc.).
- Add a general signal-expression AST and parser (either in `src/expr.rs` or a dedicated `src/signal.rs` / `src/params.rs` module):
  - `RawSignalExpr` (pre-source-resolution AST):
    - `Num(f64)` (note literals in `pitch` mode fold directly into `Num(midi)`)
    - `Slot(String)`
    - `Source(String)` (`~name`, must resolve to an envelope)
    - `Slide { name: String, dir: SlideDir, target: Expr }` (`~name<target` or `~name>target`; `target` is parsed as scalar/slot `Expr` with optional note literals when in `pitch` mode, rejecting `~`)
    - `Neg(Box<RawSignalExpr>)`
    - `Add / Sub / Mul / Div (Box<RawSignalExpr>, Box<RawSignalExpr>)`
  - Expose `parse_signal_expr(source: &str, allow_notes: bool, line: usize) -> Result<RawSignalExpr>` and a helper `parse_pitch_scalar_expr` (reusing the same primary/note-literal rules for slide targets).
  - Factor out shared note-literal parsing (`try_parse_note_literal`) so `parse_root` and `pitch` expression parsing use the exact same MIDI calculation and spelling rules.
  - Remove the old `SourceApp` / `parse_source_app` and legacy `PitchSpec` implicit-`A4` parser once replaced by `RawSignalExpr` (retaining `SlideDir` and `midi_to_freq`).
  - Keep `StepExpr` for `degree` and `tie`.

### `src/eval.rs`
- Replace `PitchParam`, `AmpParam`, and the 3-variant `Track` with unified resolved signal representations:
  - `ResolvedSignal`:
    - `Num(f64)`
    - `Slot(String)`
    - `Env(EnvelopeRecipe)`
    - `Slide { recipe: SlideRecipe, dir: SlideDir, target: Expr }`
    - `Neg(Box<ResolvedSignal>)`
    - `Add / Sub / Mul / Div (Box<ResolvedSignal>, Box<ResolvedSignal>)`
  - `SignalParam`: `Rest` | `Expr(ResolvedSignal)` (used for `pitch`, `transpose`, and `amp`, with `amp` never `Rest`).
  - Helper methods on `ResolvedSignal`:
    - `slots(&self) -> Vec<String>` (collects distinct slot names from `Slot` and `Slide.target` nodes in traversal order).
    - `max_release(&self) -> Option<f64>` (returns `Some(max_release)` if at least one `Env` is present, else `None`).
    - `has_rest_at(&self, index: usize, slot_map: &HashMap<String, SlotSeq>) -> bool` (true if any referenced slot returns `None` at `index`).
    - `validate_scalars_at(&self, index: usize, slot_map: &HashMap<String, SlotSeq>, line: usize) -> Result<()>`: called unconditionally on **every** materialized step for each `SignalParam::Expr` (not gated on whether the step or another parameter is a rest). Recursively evaluates every pure scalar/slot subtree and every `Slide.target` at `index` (where a `.` slot inside a subtree naturally returns `None` without error, while non-rest subtrees like `1/0` or `1/&zero` fail eagerly with division-by-zero or non-finite errors), and also rejects any `Div(_, rhs)` whose `rhs` is a pure scalar/slot subtree evaluating to `Some(0.0)` (catching mixed expressions like `amp=~env/0` or `amp=~env/&zero` eagerly even on zero-sample steps or before `/`).
- Per-voice compiled runtime tree `SignalTrack`:
  - `Const(f64)`
  - `Scalar(Vec<(usize, f64)>)` (piecewise-constant breakpoints for a `Slot` or pure scalar/slot subtree)
  - `Slide(Vec<Segment>)`
  - `Env(EnvelopeRecipe)`
  - `Neg(Box<SignalTrack>)`
  - `Add / Sub / Mul / Div (Box<SignalTrack>, Box<SignalTrack>)`
  - `SignalTrack::eval(&self, sample: usize, elapsed: f64, gate: f64, line: usize) -> Result<f64>`
  - Note: building `SignalTrack` for a `ResolvedSignal` over a tie group `group`:
    - Each `Slot(name)` builds `Scalar` breakpoints skipping notes in `group` where that parameter has a rest.
    - Each `Slide { recipe, dir, target }` evaluates `target` per note in `group` (supplying `None` where that parameter has a rest) and calls `slide_track(...)`. When `slide_track` produces no segments (e.g., an untied note whose `dur` rounds to a zero-sample gate while an `amp` envelope extends `voice.end` through its release tail), it returns `SignalTrack::Const(current)` so the slide always holds its target value rather than falling back to `0.0`.
    - Each `Env(recipe)` becomes `SignalTrack::Env(recipe)`.
    - Pure scalar subtrees (containing no `Env` or `Slide`) may either evaluate via their `Slot` breakpoints or be folded into a single `Scalar` breakpoint series; note that keeping `Div` nodes evaluated per note during `materialize` ensures `1/0` or `1/&zero` fails eagerly even on zero-sample steps.
- Update `Voice`:
  - Store `line: usize`, `start: usize`, `end: usize`, `gate: f64`, `pitch: SignalTrack`, `transpose: SignalTrack`, `amp: SignalTrack`.
  - When `degree` is used, build `voice.pitch` as `SignalTrack::Scalar` from the resolved `degree` MIDI breakpoints (skipping tied `degree` rests).
  - Compute `voice.end` using `amp.max_release()` (`gate + max_release` when `Some`, else `gate`).
- Update `synthesize_voices` and `synthesize_pattern` to return `Result<()>` / `Result<Vec<f64>>`:
  - Evaluate `pitch`, `transpose`, and `amp` via `SignalTrack::eval`.
  - Validate finiteness of `pitch + transpose` and `amp`.
  - Compute `freq = params::midi_to_freq((pitch + transpose).clamp(0.0, 127.0))`.
- Remove `scale_map` from `CommandRecipe`; resolve all slots in `pitch`, `transpose`, and `amp` with `SeqKind::Pitch`, `SeqKind::Transpose`, and `SeqKind::Amp` respectively.
- Ensure source resolution (`resolve_source`) validates:
  - `RawSignalExpr::Source(name)` resolves only to `adsr` (error if `slide` or undefined).
  - `RawSignalExpr::Slide { name, .. }` resolves only to `slide` (error if `adsr` or undefined).
  - Multiple occurrences of the same `~name` in one command each resolve cleanly in the command's dynamic scope.

### Migration of Existing Tests, Examples, and Documentation

Because `&NAME:` / `~NAME:`, tight slide binding, and direct MIDI `pitch` evaluation are intentional breaking changes:

- Update all `.ln` files in `examples/` (`durations.ln`, `first.ln`, `modulation.ln`, `multiline.ln`, `patterns.ln`, `scales.ln`, `selection.ln`, `variables.ln`, `voices.ln`) to use `&name:` and `~name:`, and update `examples/modulation.ln` to use parenthesized slide target syntax (`~glide<(C4+&notes)` or `C4+~glide<&notes`) and showcase general signal expressions (e.g., pitch/transpose envelope or combined modulation).
- Update existing unit and integration tests (`src/score.rs`, `src/params.rs`, `src/eval.rs`, `src/builtin.rs`, `tests/cli.rs`) to the new colon-definition syntax, direct MIDI `pitch` rules, and tight slide binding.
- Update `README.md` to document `&name:` / `~name:`, bare `name:` reservation, general signal expressions, tight slide binding, direct MIDI `pitch`, modulatable `transpose`, `max(release)` voice lifetime, and per-sample division-by-zero errors.

## 5. Edge Cases and Failure Modes

1. **Bare colon definitions**: `0: 0123`, `env: adsr ...`, and `foo:` all produce parse errors with line numbers.
2. **Invalid sigiled colon definitions**: `&: 0123`, `~: adsr ...`, `&a b: 0123`, `~env: unknown a=1`, and `~env:` all produce parse errors with line numbers.
3. **Settings containing colons**: `seg=0.1s:lin` and `a=1 seg=0.1s:exp` continue to parse as settings (not colon definitions) because `=` precedes `:`.
4. **Slide target restrictions**: `~s<~env`, `~s<(C4+~env)`, `~s1<(~s2<C4)` are rejected at parse time; `~env<C4` and bare `~s` are rejected at source resolution time.
5. **Tight slide binding**: `~s<C4+&0` parses as `(~s<C4) + &0`, while `~s<(C4+&0)` slides to `C4+&0`; `~s<(C4+&0)+~env*2` slides to `C4+&0` and adds `~env*2`; `C4+~s<&0` adds `C4` to the slide over `&0`.
6. **Note names outside `pitch`**: `amp=C4` and `transpose=C4` fail to parse; `pitch=C4`, `pitch=~env*12+C4`, `pitch=C4-1`, `pitch=C-4`, `pitch=db3+~env*2` all succeed.
7. **Direct MIDI `pitch` vs omitted `pitch`**: `: sine amp=0.5` still plays `A4` (`69`), `: sine transpose=~env*12 amp=0.5` modulates around `A4`, while `: sine pitch=&0` evaluates `&0` directly as MIDI `0..35` (no implicit `+69`).
8. **Multiple envelopes in `amp`**:
   - `amp=~e1*~e2` with releases `0.2s` and `0.5s` extends `voice.end` to `gate + 0.5s`.
   - `amp=~e1+~e2` extends to `gate + max(r1, r2)` so neither tail is clipped.
   - `amp=0.1+~e1*0.4` extends to `gate + r1` and ends at `gate + r1`.
9. **Pitch/transpose envelopes without amp envelope**: `pitch=C4+~env*12 amp=0.5` ends at `gate` (does not extend `voice.end`); with `amp=~amp_env`, `pitch`'s envelope continues evaluating through `gate + amp_env.release`.
10. **Runtime & eager division by zero**:
    - `amp=0.5/(~env)` (where `~env` starts at `0` on sample 0) fails compilation at the command's line during synthesis; `amp=0.5/(1+~env)` succeeds because the denominator stays positive (`[1, 2]`).
    - Pure scalar zero denominators—including `: sine pitch=. amp=1/0`, `pitch=&rest+1/0`, and mixed `amp=~env/0` or `amp=~env/&zero`—fail eagerly during `materialize` even on rest steps, zero-sample steps, or before `/`.
11. **Independent tied rests**: on a tied note with `pitch=C4+&p` and `transpose=&t`:
    - `&p` = `.` and `&t` = `5` holds the previous `pitch` while updating `transpose` to `5`.
    - `&p` = `7` and `&t` = `.` updates `pitch` to `C4+7` while holding the previous `transpose`.
    - `&p` = `.` and `&t` = `5` on an *untied* note creates no voice (rest), and `&p` = `7` with `&t` = `.` on an *untied* note also creates no voice (rest).
12. **Tied rest with active envelope**: `pitch=C4+&p+~env*12` on a tied note where `&p` is `.` holds the previous `&p` value while `~env` keeps advancing.
13. **Multiple slides in one expression**: e.g. `pitch=~s1<&a+~s2<&b` validates both slides' interval bounds independently and sums their interpolated values per sample. Also verify an untied slide on a zero-sample gate with an `amp` release tail holds its target value throughout the release tail (rather than falling back to `0.0`).
14. **Variable expansion into signal expressions**: `mod=~env*12` followed by `: sine pitch=C4+$mod amp=~env` expands `$mod` before signal parsing and works seamlessly.
15. **Pattern filling with signal expressions**: commands whose slots appear only inside `~` expressions (e.g. `amp=~env*&vel` or `transpose=~s<&tr`) correctly include those slots in `note_count` and pattern filling.

## 6. Acceptance Criteria

1. `cargo test` passes completely, including updated existing tests and new unit + integration tests covering all items in Section 5.
2. Every example in `examples/*.ln` compiles cleanly with `lnc` (tested via `cargo test` / CLI rendering).
3. Bare `NAME:` colon definitions are rejected with a line-numbered error; `&NAME:` defines slots and `~NAME:` defines sources.
4. General arithmetic (`+`, `-`, `*`, `/`, unary `+`/`-`, `(...)`) over scalars, `&slots`, `~adsr`, and tight-binding `~slide<target` / `~slide>target` works in `pitch`, `amp`, and `transpose`, and is rejected in non-modulatable parameters and inside slide targets.
5. Explicit `pitch` expressions evaluate directly as MIDI values with note-name literals allowed anywhere in the expression; omitted `pitch` (with no `degree`) still defaults to `A4`.
6. `transpose` always applies to the resolved pitch (whether `pitch` or `degree`, scalar or modulated) and accepts `~` sources.
7. Voice lifetime equals `gate + max(release)` across all `adsr` envelopes referenced in `amp` (or `gate` if `amp` has none).
8. Division by zero or non-finite results during either scalar materialization or per-sample signal evaluation fail compilation with a line-numbered error.
9. `README.md` accurately reflects the updated syntax and semantics.
