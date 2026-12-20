# Modular Routing, Intra-Block Taps, CV Utilities, and Score-Level Buses

## 1. Objective

Expand Linenoise's modular synthesis and routing capabilities at both the **intra-block** (per-voice / per-bus) and **cross-command** (mix-level) layers while preserving Linenoise's terse, deterministic, stack-based syntax and backwards compatibility:

1. **Intra-block signal taps, stack pushes, and 1-sample feedback:**
   - Trailing `>name` (peek & bind `$name`) and `>>name` (pop & bind `$name`) suffixes on block body lines to capture audio or control streams into block-local signals usable in any modulatable DSP parameter (enabling audio-rate modulation and eliminating stack juggling).
   - Standalone `$expr` / `~expr` lines in block bodies to push tapped signals or control signal expressions onto the audio stack.
   - Standalone `<name` lines to push the 1-sample-delayed value of a `>name` / `>>name` tap in the same section for explicit feedback loops (self-FM, filter feedback, Karplus-Strong).
2. **Stateful `lfo` DSP word inside blocks:**
   - A per-voice / per-bus stateful `lfo` block word whose `rate` (in Hz) is modulatable at audio/control rate (enabling LFOs modulated by envelopes, other LFOs, or audio signals).
3. **Modular CV / signal-conditioning DSP words:**
   - `slew` (asymmetric rise/fall lag processor), `sh` (triggered sample-and-hold), and `follow` (stereo-linked peak envelope follower).
4. **Score-level named buses (`@name:` and `@master:`), routing (`>>@bus`, `>@bus`), and `send`:**
   - Named score-level stereo mix buses (`@drums:`, `@dub:`, `@master:`) that span patterns continuously and trim trailing silence cleanly.
   - Command-level exclusive routing (`>>@bus`) and parallel sends (`>@bus`, `>@bus*EXPR`), plus an in-block `send` word for modulatable pre-/post-FX aux sends.
5. **Cross-command sidechaining and `@bus` reads:**
   - Standalone `@name` lines inside blocks to read a score-level bus's stereo audio onto the stack (both audible `@name:` buses and silent tap-only sidechain buses), resolved in topological dependency order.
   - Optional `sidechain` parameter on `compress`.

Scope boundaries:
- **Backwards compatibility:** All existing `.ln` scores, `: sine`, `~env`/`~adsr`/`~lfo`/`~slide`, instrument blocks, patterns, selections (`/` and `.`), WAV export, playback, watch mode, and range validation (`[-1.0, 1.0]` on the final mix) continue to work identically when the new syntax is not used.
- **Out of scope:** Cyclic cross-bus audio feedback (feedback loops live inside blocks via `<name` or inside delay/phaser/chorus nodes; cross-bus graphs must be acyclic), real-time MIDI/live patching, and automatic limiting/clipping on the final mix.

---

## 2. Reserved Words and Identifiers (`src/score.rs`, `src/util.rs`)

Add the five new DSP words to `RESERVED_WORDS` in `src/score.rs`:
- `"lfo"`, `"slew"`, `"sh"`, `"follow"`, `"send"`.

Block definitions (`NAME:`) may not use any name in `RESERVED_WORDS`. Top-level `~name: lfo ...` declarations remain unaffected because they begin with `~`.

Bus names (`@NAME`) must satisfy `util::is_identifier(NAME)` (dotted identifiers over `[A-Za-z0-9_]+`). `@master` is a reserved bus name designating the final mix strip.

---

## 3. Intra-Block Taps, Signal Push Lines, and 1-Sample Feedback

### 3.1 Block Body Line Forms (`src/score.rs`)

Extend `BlockLine` to support four body line forms (in addition to existing `Assign` and `Word`):

| Form | Syntax | Stack effect | Notes |
|---|---|---|---|
| Assignment | `NAME=VALUE ...` | `( -- )` | Existing. Cannot carry a tap suffix. |
| Word | `WORD [NAME=VALUE ...] [>T \| >>T]` | Word effect + tap effect | Existing `Word` with optional trailing tap suffix. |
| Signal push | `($... \| ~...) [>T \| >>T]` | `( -- sig )` + tap effect | Single signal-expression token starting with `$` or `~` (not a `~name:` declaration). |
| Feedback push | `<NAME [>T \| >>T]` | `( -- sig )` + tap effect | Pushes previous sample of tap `NAME` in the same section. |
| Bus read | `@NAME [>T \| >>T]` | `( -- sig )` + tap effect | Pushes score-level bus `@NAME` at current score sample (Section 7). |

Tap suffix parsing rules (`Option<TapSuffix>` with `TapMode::Peek` for `>` and `TapMode::Pop` for `>>`):
- A tap suffix must be the **final token** on the line. At most one tap suffix is allowed per line; multiple suffixes (e.g. `osc >a >b`) are a parse error. A standalone tap suffix (`>a` or `>>a` with no preceding word/expression) is a parse error.
- `>NAME` and `>>NAME` require `util::is_identifier(NAME)`. Empty (`>`, `>>`) or malformed (`>a..b`, `>a+b`) tap names are parse errors.
- Tap names must pass the same timing-builtin prohibition as block-local assignments (`sr`, `ch`, `bits`, `bpm`, `step`, `scale`, `root`, `mode`, `dur`, `tie`, `degree` are rejected).
- A signal-push line begins with `$` or `~` and is not a colon definition (`is_bare_colon` is `None`, so `~name: ...` inside a block remains a parse error). Only the signal-expression token and an optional trailing tap suffix are allowed on the line; extra tokens are a parse error. Signal-push lines parse with `allow_notes = false` (no note literals).
- A feedback-push line begins with `<` followed immediately by a valid dotted identifier `NAME`, plus an optional trailing tap suffix; extra tokens are a parse error.
- **Parser ordering in `src/score.rs`:**
  - In `parse_block`, check `is_bare_colon(first).is_some()` instead of `first.starts_with('~')` when detecting an empty block body so a block (or `@bus:`) starting with a `~lfo` / `~env` signal-push line parses cleanly.
  - In `parse_block_line`, classify `$`/`~` signal-push, `<` feedback-push, and `@` bus-read lines **before** checking `first.contains('=')` so braced defaults such as `${x=0.5}` or `${x=0.5}*~lfo` are not misclassified as `BlockLine::Assign`.
  - Reject literal `\u{1}` bytes anywhere in `.ln` source input in `score::parse` so user source cannot forge internal sentinel tokens.
- `bus` may **not** carry a tap suffix (compile error: `'bus' cannot carry a tap suffix`).

### 3.2 Tap Semantics, SSA Slots, Voice Lifetime, and 1-Sample Feedback (`src/eval.rs`, `src/signal_expr.rs`)

Each compiled section (`pre_bus`, `post_bus`, or `@bus:` body) owns an indexed array of stereo tap slots (`tap_count: usize`, allocated as `Vec<Frame>` initialized to `[0.0, 0.0]` per voice or bus execution) plus a `feedback_latches: Vec<(usize, usize)>` list.

- **Write-once (SSA) tap slots (`>name` / `>>name`):**
  - Requires stack depth `>= 1` after the line's main operation (otherwise `stack underflow`).
  - Every `>name` or `>>name` allocates a **fresh** write-once tap slot `id` (`tap_count += 1`), ensuring re-tapping the same name later in a section never overwrites an earlier tap captured by a lazy variable (e.g. `osc >x`, `a=$x`, `filter >x`).
  - `>name` (`Peek`): leaves the top frame on the stack `( a -- a )` and writes it to `taps[id]`.
  - `>>name` (`Pop`): pops the top frame `( a -- )` and writes it to `taps[id]`.
  - Records `last_write[name] = id` in the current section/sub-block scope and binds `name` in the current `LocalFrame` scope to an internal tap sentinel encoding `(section, id)` (e.g. `"\u{1}t<section>:<id>;"`, paralleling `SENTINEL_PITCH` and `SENTINEL_AMP`).
  - Binding takes effect on **subsequent lines only** (matching Linenoise's lexical shadowing rule, so `osc pitch=$pitch >pitch` reads the incoming `$pitch` before rebinding it).
  - Sub-block calls (`my_helper arg=$o2 >out`) pass taps through normal `$` variable expansion; taps created *inside* a called sub-block stay local to that sub-block's scope and do not leak to the caller.
- **Reading a tap via `$name`:**
  - **In a modulatable parameter (`SignalExpr`):** `signal_expr::parse_signal_expr` recognizes tap sentinels as `RawSignalExpr::Tap { post_bus: bool, id: usize }`, validated against `id < tap_count` and compiled to `SignalTrack::Tap(id)`. `ResolvedSignal::is_pure()` returns `false` for `ResolvedSignal::Tap` so `validate_scalars_at` never invokes `eval_scalar` on it. At runtime, evaluating `SignalTrack::Tap(id)` returns the mono downmix `0.5 * (taps[id][0] + taps[id][1])`.
  - **On a standalone signal-push line (`$o2`):** expands `$` variables and parses with `parse_signal_expr(..., allow_notes = false, line)`.
    - If the resulting AST is a bare `RawSignalExpr::Tap { post_bus, id }`: first check `if self.in_post && !post_bus` (rejecting pre-bus taps after `bus`), validate `id < tap_count`, and emit `DspKind::ReadTap(id)` which pushes the **full stereo frame** `taps[id]` onto the stack.
    - Otherwise, resolve and compile the `ResolvedSignal` as a `SignalTrack` (enforcing `uses_post_forbidden` when `self.in_post`) and emit `DspKind::PushSignal(mod_index)` which evaluates the track to scalar `v` (rejecting non-finite values) and pushes `[v, v]`.
  - **In scalar-only contexts** (`wave=$o2`, `unison=$o2`, `delay time=$o2`, `send to=$o2`, slide targets, top-level `~env`/`~lfo`/`~slide` declarations expanded inside a block): centralize a sentinel check (`check_no_sentinels`) on expanded text across all scalar, enum, duration, send-target, and signal-declaration parsers so internal `\u{1}` bytes are never exposed and all such uses fail with a clear diagnostic (`"a block signal tap or $pitch/$amp cannot be used where a scalar value is required"`).
  - **Crossing `bus`:** When `compile_bus` transitions from `pre_bus` to `post_bus`, pre-bus tap sentinels (`post_bus == false`) are rejected in post-bus parameters and signal-push lines (via `uses_post_forbidden` and the bare-tap check: `"pre-bus signal taps are not allowed after bus"`).
- **1-sample feedback (`<name`):**
  - `<name` looks up or allocates a dedicated feedback slot `fb_id` in the current section's (and current sub-block invocation's) `feedback_slots: HashMap<String, (usize, usize)>` (mapping `name -> (fb_id, first_line)`).
  - Emits `DspKind::ReadTap(fb_id)` pushing `taps[fb_id]`, which holds `[0.0, 0.0]` on sample 0 and the latched previous-sample value thereafter (preserving stereo `[L, R]`). Because `fb_id` is separate from write slots, `<x` works identically whether it appears before `>x`, after `>x` (e.g. a 1-sample differentiator `osc >x` / `<x` / `sub`), or between multiple `>x` writes.
  - When a section or sub-block scope finishes, every `(name, (fb_id, line))` in `feedback_slots` is matched against `last_write.get(&name)`:
    - If present with `src_id`, append `(fb_id, src_id)` to the section's `feedback_latches`.
    - If absent, fail with compile error at `line`: `"feedback '<name>' has no matching '>name' or '>>name' in this section"`.
  - At the end of each sample in `execute_program` / `execute_post_bus`, copy `for &(fb_id, src_id) in feedback_latches { taps[fb_id] = taps[src_id]; }`.
  - If a `<name` line carries a tap suffix (e.g. `<loop >>prev`), the tap write executes immediately after the push, making `$prev` available to expressions on subsequent lines.
- **Voice lifetime propagation through taps (`CommandRecipe::build_voice`):**
  - During pre-bus compilation, track for each item on the abstract compile-time stack the set of pre-bus `mod` indices whose envelopes contributed to it:
    - `PushSignal(mod_idx)` pushes `{mod_idx}`; `ReadTap(id)` pushes `tap_env_sources[id]`; `osc`/`lfo`/`ReadBus` push `{}`.
    - Stack manipulators (`dup`/`over`/`swap`/`rot`/`drop`) copy/reorder/drop source sets; unary nodes (`slew`, `follow`, `filter`, `distort`, `gain`, etc.) preserve their input's source set; binary nodes (`add`, `sub`, `mul`, `mix`, `sh`) union their two inputs' source sets.
    - `>name`/`>>name` stores the top stack item's source set in `tap_env_sources[id]` (feedback slots `fb_id` have empty source sets to avoid cycles).
  - In `CommandRecipe::build_voice`, `max_env_duration_with_amp` on each pre-bus `DspKind::Gain` node's `level` resolves `ResolvedSignal::Tap(id)` by also inspecting `tap_env_sources[id]` (acyclic because SSA write slots are strictly top-to-bottom). Thus `~env` → `slew >>e` → `gain level=$e` preserves `~env`'s release/one-shot lifetime. (Note: `slew` fall time itself and non-`gain` signal paths do not extend voice lifetime beyond envelopes reaching `gain level`.)

---

## 4. Stateful `lfo` Block DSP Word (`src/dsp/`, `src/eval.rs`)

Add `DspKind::Lfo` as a stateful block word (existing top-level `~name: lfo ...` declarations remain unchanged).

- **Stack effect:** `( -- sig )` (pushes `[val, val]`).
- **Parameters:**

| Parameter | Type | Default | Domain / Behavior |
|---|---|---|---|
| `shape` | Scalar | `sine` | `sine`, `tri`, `saw`, `square`, `rand.step`, `rand.smooth` (reuses `LfoShape::parse`) |
| `rate` | **Mod** | `1` | Frequency in Hz; clamped `>= 0.0` at runtime |
| `phase` | Scalar | `0` | Finite number in cycles (explicitly checked with `is_finite()`, wrapped via `wrap_unit`) or `"free"` (seeded deterministically via `util::hash_unit(seed, voice_index, unison_index, node_index)`) |
| `seed` | Scalar int | `0` | Exact integer `i64` for `rand.step` / `rand.smooth` and `phase=free` |

- **Runtime state (`dsp::Lfo` or `signal::LfoState`):**
  - Holds `shape: LfoShape`, `sr: f64`, `seed: i64`, and `cycles: f64` (initialized to `initial_phase`).
  - Per sample: evaluates waveform at current `self.cycles` using the same bipolar `[-1.0, 1.0]` formulas as `LfoRecipe::value` (so sample 0 starts at exact `initial_phase`), then advances `self.cycles += rate.max(0.0) / self.sr`.
  - Pre-bus: instantiated per voice (and unison sub-voice), matching `sync=key`. `bus unison=N phase=...` continues to offset `osc` initial phase only (it does not offset pre-bus block `lfo` phase).
  - Post-bus / `@bus:`: instantiated once for the command/bus, running continuously across the timeline.
- **Note on `rate`:** Because `rate` is a full `Mod` signal expression (allowing `rate=2+~env*6` or `rate=1+$lfo1*4`), `hz` suffixes are not used inside `lfo` block expressions; plain numbers/expressions are in Hz.

---

## 5. Modular CV / Signal-Conditioning DSP Words (`src/dsp/fx.rs` or `src/dsp/cv.rs`, `src/eval.rs`)

### 5.1 `slew` — Asymmetric Slew Limiter / Lag Processor

- **Stack effect:** `( a -- out )`
- **Parameters:**
  - `rise` (Scalar duration `b`/`s`/`ms`, finite `>= 0.0`, default `0s`)
  - `fall` (Scalar duration `b`/`s`/`ms`, finite `>= 0.0`, default = `rise`)
- **State & math:**
  - Per-channel state `y: [f64; 2]`, initialized to `[0.0, 0.0]`.
  - Precomputed coefficients: `coeff(d) = if d == 0.0 { 0.0 } else { (-1.0 / (d * sr)).exp() }` (matching `Compress`).
  - Per sample, per channel `c`:
    - `let coeff = if input[c] > self.y[c] { rise_coeff } else { fall_coeff };`
    - `self.y[c] = coeff * self.y[c] + (1.0 - coeff) * input[c];`
  - Returns `self.y`. When `rise == 0s` and `fall == 0s`, `slew` is exact identity.

### 5.2 `sh` — Triggered Sample-and-Hold

- **Stack effect:** `( in trig -- out )` (`trig` is top of stack, `in` is second on stack).
- **Parameters:**
  - `threshold` (**Mod**, default `0.0`)
- **State & math:**
  - Stereo `held: [f64; 2]` initialized to `[0.0, 0.0]`, and `prev_trig: f64` initialized to `0.0`.
  - Per sample:
    - `let t = 0.5 * (trig[0] + trig[1]);`
    - `if self.prev_trig <= threshold && t > threshold { self.held = input; }`
    - `self.prev_trig = t;`
    - Returns `self.held`.
  - With a default `threshold=0` and a square LFO starting at `+1.0`, sample 0 latches immediately (`0.0 <= 0.0 && 1.0 > 0.0`) and re-latches on every subsequent rising edge.

### 5.3 `follow` — Amplitude Envelope Follower

- **Stack effect:** `( a -- env )`
- **Parameters:**
  - `attack` (Scalar duration `b`/`s`/`ms`, finite `>= 0.0`, default `5ms`)
  - `release` (Scalar duration `b`/`s`/`ms`, finite `>= 0.0`, default `100ms`)
- **State & math:**
  - Stereo-linked state `env: f64`, initialized to `0.0`.
  - `attack_coeff` / `release_coeff` computed identically to `slew` / `Compress`.
  - Per sample:
    - `let peak = input[0].abs().max(input[1].abs());`
    - `let coeff = if peak > self.env { attack_coeff } else { release_coeff };`
    - `self.env = coeff * self.env + (1.0 - coeff) * peak;`
    - Returns `[self.env, self.env]` (unipolar `>= 0.0`).

---

## 6. Score-Level Named Buses (`@name:`, `@master:`), Routing, and `send`

### 6.1 Bus Block Definition (`@NAME:`) (`src/score.rs`, `src/eval.rs`)

A top-level line beginning with `@` defines a score-level mix bus strip:

```text
@NAME: [tail=DURATION] [>>@TARGET]
<body>
```

Parsing and validation rules:
1. `NAME` must satisfy `util::is_identifier(NAME)`. The header must contain `:` immediately after `@NAME` (no spaces before `:`).
2. Optional header tokens after `@NAME:` (in any order, at most one of each):
   - `tail=VALUE`: finite non-negative duration (default `10s`).
   - `>>@TARGET`: exclusive output target bus (`util::is_identifier(TARGET)`). Forbidden on `@master:` (`"'@master' cannot route to another bus"`). When omitted on any bus other than `@master`, output routes to `@master`.
   - Any other token on the header line is a parse error.
3. Delimitation matches instrument blocks (`NAME:`): skip blank/comment lines after the header, read consecutive non-blank lines until blank line, selection marker (`/` or `.`), or EOF. An empty body is a parse error (`"empty bus definition"`).
4. Placement & uniqueness:
   - Global only (must appear before the first pattern or after a blank line; marks `seen_music = true`).
   - Each `@NAME:` may be defined **at most once** in a score; a second `@NAME:` definition is a compile error (`"bus '@NAME' is already defined"`).
   - Survives `/` selection markers (just like instrument blocks and signal declarations).
5. Compilation scope & body rules:
   - **All** defined `@NAME:` blocks are compiled and validated in `Evaluator::finish()` (even if no command routes to them) against the final global scope, after evaluating and validating global `bpm` (finite and `> 0.0`), allowing forward references to helper blocks and `~lfo` declarations.
   - Base scope installs `SENTINEL_AMP` and `SENTINEL_PITCH` (just like `BlockCompiler::new`) so `$amp` and `$pitch` are rejected inside `@NAME:` with clear diagnostics rather than expanding global/default `amp=1`.
   - Starts at stack depth `1` (the summed stereo input fed into `@NAME`) and must end at stack depth `1`.
   - Runs under **post-bus** rules: `bus` is rejected with `"'bus' is not allowed inside a '@bus' block"`; `&slot` sequences, `~env`/`~adsr`, `~slide`, `$pitch`, `$amp`, and `filter track=` are forbidden.
   - `lfo`, `slew`, `sh`, `follow`, `send`, taps (`>name`, `>>name`), signal pushes (`$...`, `~...`), `<name` feedback, `@other` bus reads, block-local assignments, and helper sub-block calls (without `bus` or pre-bus features) are all allowed.

### 6.2 Command-Level Routing Suffixes (`>>@bus`, `>@bus`, `>@bus*EXPR`)

Extend `Command` in `src/score.rs` with `route: Option<String>` and `sends: Vec<(String, Option<String>)>`:

```text
: kick  pitch=&k amp=0.5 >>@drums
: lead  degree=&m amp=0.2 >@dub*0.35
: snare pitch=&s amp=0.3 >>@drums >@dub*0.25 >@sc
```

Rules:
- In `parse_command`, recognize tokens starting with `>` **before** checking `part.find('=')` (so `>@dub*${lvl=0.5}` parses as a send rather than a malformed parameter name):
  - `>>@NAME`: exclusive primary destination (replaces default `@master`). At most one `>>@NAME` per command; a second `>>@NAME` is a compile error (`"command may have at most one '>>@bus' route"`). `>>@NAME*EXPR` is a parse error (only `>@NAME*EXPR` accepts a gain multiplier).
  - `>@NAME`: parallel send to `@NAME` with gain `1.0`.
  - `>@NAME*EXPR`: parallel send to `@NAME` scaled by `EXPR`. `EXPR` is variable-expanded in the command's local scope, parsed as a slot-free scalar (`parse_scalar`), and explicitly validated with `value.is_finite()`.
  - Duplicate `>@NAME` targeting the same bus on one command is a compile error (`"duplicate send to '@NAME'"`).
  - Tokens starting with `>` or `>>` that are not followed by `@` and a valid identifier (or `@NAME*<non-empty>` for `>`) are parse errors.
- Routing works identically on both `: sine` and `: BLOCK` commands.
- Note: a command's local scope bindings (`NAME=VALUE`) are installed before evaluating `EXPR` in `>@NAME*EXPR`, so command-local variables (e.g. `send_lvl=0.3 >@dub*$send_lvl`) work naturally.

### 6.3 In-Block `send` Word

Add `DspKind::Send` as a post-bus / `@bus:` stack word:

```text
send to=@dub level=0.35
send to=@dub level=0.2+~lfo*0.15
```

- **Stack effect:** `( a -- a )` (peeks top of stack, scales both channels by `level`, and accumulates into `@NAME` at the current score sample `score_start + sample`).
- **Parameters:**
  - `to` (Scalar, required): after `$` variable expansion, must have the form `@NAME` where `util::is_identifier(NAME)`.
  - `level` (**Mod**, optional, default `1.0`): post-bus signal expression (may reference `~lfo`, taps, block `lfo`, etc.).
- **Context restriction:** Allowed only in a command's **post-bus** section and inside **`@NAME:`** bus blocks. Using `send` before `bus` (or in a voice-only block) is a compile error (`"'send' is only allowed after bus or inside a '@bus' block"`).
- **Sub-blocks:** A helper sub-block containing `send` may be called from a post-bus section or `@bus:` block (and is rejected if called pre-bus).

---

## 7. Reading `@bus` (`@NAME`), Silent Sidechain Buses, and `compress sidechain=`

### 7.1 Reading `@NAME` on the Stack

Inside any instrument block (pre-bus or post-bus) or `@BUS:` block body, a standalone line `@NAME` (with optional trailing `>tap` or `>>tap` suffix) pushes the stereo frame of bus `@NAME` at the current score sample (`score_start + sample`) onto the stack `( -- sig )`:

```text
@kick >>sc
compress threshold=-20 ratio=6 attack=2ms release=120ms sidechain=$sc
```

Rules:
- `NAME` must satisfy `util::is_identifier(NAME)`.
- Reading `@master` is a compile error (`"'@master' cannot be read as a signal"`).
- Samples outside `@NAME`'s rendered buffer length read `[0.0, 0.0]`.
- When `@NAME:` is defined, readers receive `@NAME:`'s **post-processed** output.
- When `@NAME:` is not defined (silent sidechain bus), readers receive the summed raw audio sent into `@NAME`.

### 7.2 `compress` Optional `sidechain` Parameter (`src/dsp/fx.rs`, `src/eval.rs`)

Extend `compress` with an optional `sidechain` **Mod** parameter:
- When omitted: peak detector reads `input[0].abs().max(input[1].abs())` (unchanged).
- When present: peak detector reads `sidechain_val.abs()` (clamped `>= 1e-12`), and the computed gain reduction is applied to `input`.
- Because `sidechain` is a standard `Mod` parameter, passing a tapped bus signal (`@kick >>sc` → `sidechain=$sc`) uses the standard mono downmix `0.5 * (L + R)` (for stereo-linked peak detection of wide stereo sidechains, use `@bus` → `follow` → `gain` or `sidechain=$env`).

### 7.3 Bus Existence Validation (Typo Protection & Selections)

To prevent silent typos while supporting both silent sidechain buses and `/` selection auditioning:
- Track across the whole parsed score (before and after `/` markers):
  - `defined_buses`: all `@NAME:` blocks defined.
  - `ever_sent_buses`: all `@NAME` targets of `>>@NAME`, `>@NAME`, or `send to=@NAME` across all prepared commands and `@bus:` blocks.
  - `ever_read_buses`: all `@NAME` reads across all prepared commands and `@bus:` blocks.
- Validation at `Evaluator::finish()`:
  1. For every bus `@NAME` (`NAME != "master"`) sent to by any selected command or `@bus:` block: if `NAME` is neither in `defined_buses` nor in `ever_read_buses`, fail with `"undefined bus '@NAME'"`.
  2. For every bus `@NAME` read by any selected command or `@bus:` block: if `NAME` is neither in `defined_buses` nor in `ever_sent_buses`, fail with `"undefined bus '@NAME'"`.
- Consequences:
  - A typo `: kick >>@drusm` (neither defined nor read) fails cleanly at compile time.
  - A silent sidechain bus (`: kick >>@sc` with `@sc` read by `@bass:`) succeeds and is **not** mixed into `@master`.
  - If a pattern before `/` fed `@sc` and a selected pattern after `/` reads `@sc`, `@sc` is in `ever_sent_buses`, so selection auditioning succeeds and reads `[0.0, 0.0]` cleanly.

---

## 8. Execution Architecture and Dependency Scheduling (`src/eval.rs`)

### 8.1 Unified Command & Bus Execution Graph

When a score has no defined `@bus:` blocks, no command `route`/`sends`, and no `DspKind::Send` or `DspKind::ReadBus` nodes inside any selected command's compiled block, `Evaluator::finish()` preserves its fast path (rendering patterns in parallel via `std::thread::scope` and summing directly into `mix`).

When any `@bus` feature is present:
1. **Collect score-level nodes:**
   - **Command instances:** Each command in each selected pattern (storing `line: usize` on `CommandMeta` so zero-voice / rest-only commands still report accurate line numbers for bus errors, along with `score_start_sample`, voices, primary route target defaulting to `"master"`, command-level `sends`, post-bus `send` targets, and pre-/post-bus `@bus` read dependencies).
   - **Bus nodes:** Every referenced bus name (all defined `@NAME:` blocks, all silent sidechain buses, and `"master"`).
2. **Build deduplicated directed dependency edges:**
   - Command `C` → Bus `B` for `C`'s primary destination, every `>@B` send, and every post-bus `send to=@B`.
   - Bus `B` → Command `C` for every `@B` read in `C`'s pre-bus or post-bus section.
   - Bus `A` → Bus `B` when `@A:` routes to `B` (`>>@B` or default `"master"`) or contains `send to=@B`.
   - Bus `A` → Bus `B` when `@B:` reads `@A`.
   - Deduplicate `(u, v)` edges before computing Kahn's in-degrees (e.g. a command reading `@sc` in both pre- and post-bus, or `@drums:` defaulting to `@master` while also calling `send to=@master`).
3. **Cycle detection & wave scheduling (Kahn's topological sort):**
   - If any node remains unvisited after Kahn's algorithm, extract and report a cycle diagnostic (e.g. `"cyclic bus routing involving '@a'"`).
   - Group ready nodes into topological waves: within each wave, independent command renders (or independent bus renders) can execute in parallel via `std::thread::scope`, then sum their outputs into their destination bus buffers in deterministic source order (preserving bit-exact floating-point addition order).
4. **Bus processing & tail length:**
   - For each defined bus `@NAME:` (including `@master:`):
     - Its input buffer is the accumulated stereo sum of all feeders. Define `active_end = max(input.len(), max_len_of_read_buses)` so derived buses with no direct feeders that read another bus (e.g. `@kick_env:` reading `@kick`) still execute over the read bus's duration.
     - If `active_end == 0` (no feeders and all read buses are empty), output is empty (`Vec::new()`).
     - Otherwise, compute `quiet_samples = max(round(0.1 * sr), max_chain_delay_samples(nodes)) + 1` and `max_end = active_end + round(tail * sr)`.
     - Run `execute_post_bus` starting at `score_start = 0` (safely reading `[0.0, 0.0]` for input samples past `input.len()`), resetting `quiet = 0` whenever either the main stack output `top` **or** any `send` node's scaled output exceeds `1e-5` on either channel, and trimming the main output to `max(active_end, last_audible)` up to the quiet-window stop point.
     - Accumulate the bus's output into its destination bus (if `NAME != "master"`) and its trimmed `send` buffers into their target buses.
   - For a silent sidechain bus (not defined as `@NAME:`): its buffer is simply its accumulated feeder sum, immediately available to downstream readers and never added to `@master`.
5. **Final validation & channel output:**
   - The final stereo buffer is `@master`'s output (processed through `@master:` if defined, otherwise the raw sum fed into `@master`).
   - Run the existing `[-1.0, 1.0]` finite range validation and `ch=1` / `ch=2` output conversion unchanged.

### 8.2 Sample-Exact Send Accumulation

When a command or `@bus:` executes `send to=@B level=L`:
- Each command/bus execution owns small local send buffers `Vec<(String, Vec<Frame>)>` (one per distinct `send` target in its nodes) rather than mutating shared global buffers concurrently.
- Before accumulating a local send buffer into target bus `@B`, trim trailing silence to the last sample where `|L| > 1e-5 || |R| > 1e-5` (so a 10 s tail cap never pads downstream buses' `active_end` with trailing silence).
- After the command/bus finishes executing, its trimmed local send buffers are summed into the corresponding score-level bus buffers in deterministic source order.
- This keeps parallel execution lock-free and bit-exact.

---

## 9. Error Handling and Edge Cases

All new diagnostics must carry accurate source line numbers (`Error::at(line, ...)`):

1. **Tap & feedback errors:**
   - Duplicate tap suffix on one line (`osc >a >b`) → parse error.
   - Invalid tap name or timing builtin tap name (`osc >bpm`, `osc >a..b`) → parse/compile error.
   - `bus >a` → compile error.
   - Stack underflow on `>a` / `>>a` → compile error.
   - Reading pre-bus tap `$a` after `bus` → compile error.
   - Using `$a` tap in a scalar-only parameter or slide target → compile error with clear message.
   - Unmatched `<loop` without `>loop` / `>>loop` in the same section/sub-block → compile error at `<loop`'s line.
2. **CV & `lfo` word errors:**
   - Unknown `lfo` shape, negative `slew` `rise`/`fall`, negative `follow` `attack`/`release`, invalid `phase`/`seed` → compile error at the word's line.
   - Stack underflow on `slew` (needs 1), `follow` (needs 1), `sh` (needs 2) → compile error.
3. **Bus & routing errors:**
   - Empty `@bus:` body, malformed `@bus:` header tokens, `>>@target` on `@master:`, duplicate `@bus:` definition, `@bus:` inside an open pattern → parse/compile error.
   - `bus`, `&slot`, `~env`, `~slide`, `$pitch`, `$amp`, `filter track=` inside `@bus:` → compile error.
   - `send` in pre-bus section or voice-only block → compile error.
   - Multiple `>>@bus` or duplicate `>@bus` on a command → compile error.
   - Non-finite or slot-bearing expression in `>@bus*EXPR` → compile error.
   - Reading `@master` on the stack → compile error.
   - Undefined bus sent to (and never read) or read (and never defined/sent to) → compile error.
   - Cyclic bus routing (direct self-loop `@a: >>@a`, `@a:` sending to `@a`, mutual `@a:` ↔ `@b:`, or command reading a bus it feeds) → compile error.
   - Out-of-range final mix (`|sample| > 1.0`) after `@master:` → existing range error (note: intermediate bus buffers are allowed to exceed `1.0` before `@master:` compresses/attenuates them, matching how pre-bus voices sum before `distort`/`gain`).

---

## 10. Acceptance Criteria

1. **Intra-block taps, signal push, and feedback:**
   - Unit tests verify `>name` (peek) and `>>name` (pop) bind `$name` with lexical shadowing, work in modulatable parameters (`filter freq`, `osc pw`, `gain level`, etc.) at audio rate, preserve stereo on bare `$name` push lines, downmix to mono in scalar signal expressions, forward cleanly into helper sub-blocks, and reject pre-bus taps after `bus` and taps in scalar contexts.
   - Unit tests verify `~lfo` / `~env` pushed onto the stack can be processed by DSP words (e.g. `filter`, `slew`) and tapped back into `$name`, and that routing `~env` through `slew >>e` into `gain level=$e` preserves the envelope's release/one-shot voice lifetime.
   - Unit tests verify `<name` reads `[0.0, 0.0]` on sample 0 and the previous sample's `>name` / `>>name` value on sample `n >= 1` (including self-FM, `>x` before `<x` differentiator, and re-tapping without aliasing earlier lazy variables), and fails cleanly when unmatched.
2. **Stateful `lfo` block word:**
   - Unit tests verify all 6 shapes, `phase=free`, `seed`, and audio/control-rate `rate` modulation (e.g. envelope-modulated LFO rate differs from constant rate and stays finite in `[-1.0, 1.0]`).
3. **CV utilities (`slew`, `sh`, `follow`):**
   - Unit tests verify `slew` exact bypass at `0s` and asymmetric rise/fall lag behavior on a step input.
   - Unit tests verify `sh` latches on sample 0 when trigger starts above threshold, holds between triggers, and re-latches on rising edges only.
   - Unit tests verify `follow` tracks amplitude envelope with distinct attack and release times and stays non-negative.
4. **Score-level buses, sends, and `@master:`:**
   - Unit tests verify `>>@bus` routes exclusively (not doubled in `@master`), `>@bus` and `>@bus*EXPR` send parallel scaled copies, and post-bus `send to=@bus level=...` works with modulatable level.
   - Unit tests verify `@bus:` delay/chorus tails persist seamlessly across pattern boundaries and trim after the quiet window (capped by `tail=`).
   - Unit tests verify bus-to-bus chaining (`@drums: >>@submix`), `@master:` processing (including attenuating an intermediate `> 1.0` sum back into `[-1.0, 1.0]`), and typo rejection for undefined/unread buses and cyclic routing.
5. **Sidechaining & `@bus` reads:**
   - Unit tests verify reading an audible `@kick:` bus and a silent undefined `@sc` bus via `@name` (in `@bus:`, post-bus, and pre-bus), ducking via `follow` + `gain` and via `compress sidechain=$sc`, and `/` selection compatibility when feeders precede `/`.
6. **CLI, docs, and examples:**
   - Fast inline CLI tests in `tests/cli.rs` verify end-to-end WAV rendering of taps, feedback, CV words, `@bus:` sends, `@master:`, and sidechaining.
   - Update `README.md` with documentation for all new syntax and DSP words, and add a concise musical example in `examples/` demonstrating the new modular routing and modulation features.
   - All existing unit and CLI tests pass with zero regressions and no clippy warnings in modified files.
