# Unify Commands (`: lines`) and Blocks

## 1. Objective

Bring Linenoise's pattern commands (`: lines`) and stack blocks (`NAME:` and `@NAME:`) onto a single shared parsing, compilation, and execution pipeline, retiring `: sine` completely:

1. **Remove `: sine` altogether and unify the voice pipeline:**
   - Remove `"sine"` from `score::RESERVED_WORDS` (users may now even define their own `sine:` block if desired) and remove the hardcoded `: sine` branch in `Evaluator`, `CommandRecipe`, and `render` (`synthesize_sine_voice`).
   - Every command now compiles to a `BlockTemplate` and renders through one unified voice/program pipeline (`CommandRecipe::dsp`, `Voice::program`, and `CommandMeta::template` become non-`Option`).
   - Replace `: sine` across all shipped examples, `README.md`, and existing tests with concise `: osc ...` (adding `| gain` only where global or leading-segment `amp` is needed).
2. **Add `amp` to `osc`, standardize amplitude slots on `SeqKind::Amp`, and default pre-bus `gain` to `VoiceAmp`:**
   - Add an optional modulatable `amp` parameter to `osc` (default `1.0`, voice-lifetime-aware via `DspSpec::lifetime_mod()`, zero per-sample overhead when omitted).
   - Resolve `&slot` sequences inside `osc amp=` and `gain level=` with `SeqKind::Amp` (`0..z` -> `0.0..1.0`, `.` -> `0.0`) via a dedicated `dsp_amp_slots` map, eliminating any split between command `amp=&vel` and block/inline `osc amp=&vel` / `gain level=&vel`.
   - Fix `osc` omitted `sync.pitch` so `osc pitch=C4` works cleanly after `bus` and inside `@bus:` blocks when `sync` is omitted.
   - Default bare `gain` (omitted `level=`) to the voice's `VoiceAmp` track in pre-bus sections while keeping `1.0` in post-bus / `@bus:` sections.
   - No hidden `gain` nodes are ever inserted automatically.
3. **Pipe (`|`) notation inside blocks, `@bus:` blocks, and `: lines`:**
   - Allow `|`-separated segments on any line inside `NAME:` instrument blocks and `@NAME:` score-level bus blocks, parsed through the exact same `parse_block_line` helper as multi-line block bodies.
   - Allow single-generator DSP `: lines` (e.g., `: osc pitch=C4 amp=0.3`, `: osc wave=saw pitch=C4 amp=&vel >>@synth`) and `|`-separated inline DSP chains on `: lines` (e.g., `: osc wave=saw degree=&m | filter freq=800 | gain >>@verb` or `: degree=&m amp=&vel | osc wave=saw | fold drive=3 | gain`), compiled directly as an anonymous inline `Block` through `BlockCompiler`.
4. **Documentation, tests, and examples:**
   - Update `README.md` to remove `: sine` and document `osc amp=`, `SeqKind::Amp` on `osc amp=` / `gain level=`, bare `gain`, `|` piping in blocks and `: lines`, and inline DSP `: lines`.
   - Migrate all 11 existing `examples/*.ln` files that use `: sine` to concise `: osc ...` (with `| gain` only where needed), and add `examples/inline.ln` demonstrating inline `: lines`, `|`-piped blocks, `osc amp=`, and bare `gain`.
   - Comprehensive parser, DSP, evaluator, and CLI tests.

Scope boundaries:
- **Intentional breaking change (`: sine` removed):** `: sine` is no longer a built-in command; without a user-defined `sine:` block, `: sine` reports `"unknown command 'sine'"`. Existing scores using `: sine` migrate to `: osc ...` (or `: osc ... | gain`, or a two-line user block `sine:\nosc\ngain`). All other existing syntax — named blocks, patterns, selections, bus routing, slots, signals, and CLI flags — remains backwards-compatible.
- **Public AST note:** `score` is `pub mod score` in `src/lib.rs`, so replacing `Command::name: String` with `Command::target: CommandTarget` is a public AST change (no external callers in the workspace outside `src/score.rs` and `src/eval/evaluator.rs` construct or inspect `Command`).
- **Out of scope:** Implicit ambient-scope parameter reading on built-in DSP words, hidden auto-inserted `gain` nodes, calling `bus`-bearing named blocks from inside another block or inline pipe chain, and changes to slot (`&name:`) or signal (`~name:`) syntax.

---

## 2. Remove `: sine` & Unify the Voice Pipeline

### 2.1 Remove `"sine"` as a Built-In Command (`src/score.rs`, `src/eval/evaluator.rs`)

- Remove `"sine"` from `score::RESERVED_WORDS` (so `sine:` is now a valid user-defined block name, with zero special-case command words remaining in the language).
- Remove the `if command.name != "sine"` branch in `Evaluator::prepare_command`; every `CommandTarget::Named(name)` looks up `self.blocks.get(name)` directly, returning `Error::at(command.line, format!("unknown command '{}'", name))` if undefined.

### 2.2 Remove Special-Cased `: sine` Execution (`src/eval/command.rs`, `src/eval/evaluator.rs`, `src/eval/render.rs`)

- Change `CommandRecipe::dsp` from `Option<Arc<BlockTemplate>>` to `Arc<BlockTemplate>`.
- Change `Voice::program` from `Option<VoiceProgram>` to `VoiceProgram`.
- Change `CommandMeta::template` from `Option<Arc<BlockTemplate>>` to `Arc<BlockTemplate>`.
- Delete `synthesize_sine_voice` and the now-unused `use crate::params;` import from `src/eval/render.rs`.
- Simplify `CommandRecipe::build_voice`, `CommandRecipe::materialize`, `Evaluator::record_command_buses`, `Evaluator::commit_pattern`, `Evaluator::validate_buses`, `uses_score_buses`, `render_command_voices`, `render_command`, and `render_with_buses` by removing the `None` (`: sine`) branches.

---

## 3. `osc` `amp` Parameter, `SeqKind::Amp` Plumbing, & Bare `gain`

### 3.1 `DspSpec::lifetime_mod` Hook & `CompileCtx::mod_amp` (`src/dsp/mod.rs`, `src/eval/program.rs`, `src/eval/compile.rs`, `src/eval/command.rs`, `src/eval/evaluator.rs`)

- Add an optional method with a default implementation to `DspSpec` in `src/dsp/mod.rs`:
  ```rust
  /// Optional modulatable amplitude parameter whose envelopes extend voice
  /// lifetime (mirrors `gain level=`).
  fn lifetime_mod(&self) -> Option<ModId> {
      None
  }
  ```
- Add `fn mod_amp(&mut self, value: &str, line: usize) -> Result<ModId>` to `CompileCtx` in `src/dsp/mod.rs` (same parsing and validation as `mod_signal(..., allow_notes: false)`, but tagging the registered mod with `SeqKind::Amp`).
- Track per-mod sequence kinds in `DspTemplate` (`src/eval/program.rs`):
  - Add `pub mod_kinds: Vec<SeqKind>` parallel to `pub mods: Vec<ResolvedSignal>` (each entry is `SeqKind::Numeric` for `mod_signal`/`mod_duration`/`const_mod`/`default_voice_pitch`, or `SeqKind::Amp` for `mod_amp`).
- Add `pub dsp_amp_slots: HashMap<String, SlotSeq>` to `CommandRecipe` (`src/eval/command.rs`):
  - In `Evaluator::prepare_command`: collect slot references from `template.pre_bus.mods` (and `post_bus.mods`, which have no slots) partitioned by `mod_kinds`: `SeqKind::Numeric` refs populate `recipe.dsp_slots`, and `SeqKind::Amp` refs populate `recipe.dsp_amp_slots` via `resolve_slots(..., SeqKind::Amp, line)`.
  - In `CommandRecipe::note_count`: include `&self.dsp_amp_slots`.
  - In `CommandRecipe::materialize` and `CommandRecipe::build_program`: select `&self.dsp_amp_slots` when `mod_kinds[i] == SeqKind::Amp`, else `&self.dsp_slots`.
  - Because `SeqKind::Amp` maps `0..z` -> `0.0..1.0` and `.` -> `Some(0.0)`, `&vel` velocity slots work identically on command `amp=&vel`, inline `: osc wave=saw pitch=C4 amp=&vel`, and inside named blocks (`osc amp=&vel`, `gain level=&vel`). Even reusing the same slot name `&x` in both `filter freq=200+&x*100` (`Numeric`) and `osc amp=&x` (`Amp`) resolves cleanly without conflict.
- In `CommandRecipe::build_voice`, collect envelope durations from every pre-bus node that provides a lifetime mod:
  - `DspOp::Gain { level }` -> `Some(*level)`
  - `DspOp::Block(spec)` -> `spec.lifetime_mod()`
  Both pass into `collect_env_duration_with_taps`, so envelopes arriving directly (`amp=~env`), via `$amp`, or through taps (`~env | slew >>e` -> `osc amp=$e`) all extend voice lifetime identically.

### 3.2 Optional `amp` Parameter & Post-Bus `sync.pitch` Fix on `osc` (`src/dsp/osc.rs`)

- Add `"amp"` to `osc::compile`'s `collect_params` allow-list:
  `["wave", "pitch", "pw", "detune", "phase", "fm", "sync", "sync.pitch", "seed", "amp"]`.
- Store `amp: Option<ModId>` on `OscSpec`:
  - When `"amp"` is present in `map`: `Some(ctx.mod_amp(value, line)?)`.
  - When omitted: `None`.
- Implement `DspSpec::lifetime_mod(&self) -> Option<ModId> { self.amp }`.
- Fix `sync.pitch` when `sync` is omitted so `osc pitch=C4 [amp=...]` works after `bus` and inside `@bus:` blocks:
  ```rust
  let has_sync = map.contains_key("sync");
  let sync = mod_or_default(ctx, &map, "sync", 0.0, line, false)?;
  let sync_pitch = match map.get("sync.pitch") {
      Some(value) => ctx.mod_signal(value, line, true)?,
      None if !has_sync => ctx.const_mod(0.0),
      None if ctx.in_post() => {
          return Err(Error::at(line, "osc sync.pitch is required after bus"));
      }
      None => ctx.default_voice_pitch(line)?,
  };
  ```
- In `OscProcessor::process`:
  ```rust
  let amp = match self.spec.amp {
      Some(id) => ctx.eval_mod(id, line)?,
      None => 1.0,
  };
  let value = self
      .state
      .process(freq, detune, pw, fm_index, mod_mono, sync, sync_freq)
      * amp;
  stack.push([value, value]);
  ```
- Properties:
  - Zero extra `eval_mod` work on existing `osc` calls without `amp=`.
  - Works in both pre-bus and post-bus / `@bus:` sections (`ctx.mod_amp` enforces `uses_post_forbidden` after `bus`, rejecting `~env`/`$amp`/`&slot` post-bus while allowing scalars and LFOs).
  - Backwards-compatible: existing `osc` calls omit `amp` and continue outputting full-scale `[-1.0, 1.0]`.

### 3.3 Bare `gain` Default (`src/eval/compile.rs`)

- Update `BlockCompiler::compile_builtin` for `"gain"`:
  ```rust
  "gain" => {
      let map = collect_params(params, &["level"], line)?;
      self.apply_effect(1, 0, line, word)?;
      let level = match map.get("level") {
          Some(value) => self.mod_amp(value, line)?,
          None if self.in_post => self.push_signal(ResolvedSignal::Num(1.0), SeqKind::Numeric),
          None => self.push_signal(ResolvedSignal::VoiceAmp, SeqKind::Amp),
      };
      self.push_node(DspOp::Gain { level }, line);
  }
  ```
- **Scoping semantics (matching `osc`'s omitted `pitch`):**
  - Pre-bus (`!self.in_post`): bare `gain` resolves directly to `ResolvedSignal::VoiceAmp` (the command's voice amplitude track — populated by global `amp=`, `: amp=... | ...`, or named-block `: blk amp=...`), and propagates its envelope duration to voice lifetime.
  - Consistent with `osc`'s omitted `pitch` (`ResolvedSignal::VoicePitch`) and the "no implicit ambient-scope reading" rule, a block-local `amp=0.3` assignment (`blk:\namp=0.3\nosc\ngain`) or sub-block argument (`helper amp=0.3` where `helper` uses bare `gain`) does **not** override bare `gain`; use explicit `gain level=$amp` when you want to read a block-local `amp` variable.
  - Post-bus / `@bus:` (`self.in_post`): bare `gain` remains `1.0` (unity pass-through, never triggering a post-bus `$amp` error).
  - Explicit `gain level=...` now uses `mod_amp` (`SeqKind::Amp` for any `&slot` references, completely backwards-compatible with all scalar/signal expressions).

---

## 4. Pipe (`|`) Syntax in Blocks, `@bus:` Blocks, and `: lines`

### 4.1 Shared Pipe Splitter (`src/score.rs`)

Add a helper `parse_block_lines(trimmed: &str, line: usize) -> Result<Vec<BlockLine>>`:
- `|` is reserved **unconditionally** as the pipe separator on block, `@bus:`, and `: line` statements (no brace-aware scanning is needed because `|` is only otherwise used as the trailing non-cycling suffix on top-level `&slot:` definitions and never appears in expressions, identifiers, or defaults).
- Split `trimmed` on `'|'`.
- For each raw segment:
  - Trim leading/trailing ASCII whitespace.
  - If empty (e.g., `| osc`, `osc |`, `osc | | filter`), return `Error::at(line, "empty pipe segment")`.
  - Parse via `parse_block_line(segment, line)?` and push to the result.
- Use `parse_block_lines` in both `parse_block` (`NAME:`) and `parse_bus` (`@NAME:`):
  - `body.extend(parse_block_lines(trimmed, line)?);`
  - Every `BlockLine` form (`Assign`, `Word`, `SignalPush`, `FeedbackPush`, `BusRead`, with optional trailing `>tap`/`>>tap`) works identically whether written across multiple lines or joined with `|` on one line (or mixed in the same block).
  - `Block.body` and `BusBlock.body` remain `Vec<BlockLine>` with zero AST changes.

### 4.2 Command AST & Parsing (`src/score.rs`)

Replace `Command::name: String` with `Command::target: CommandTarget`:

```rust
/// What a `: line` invokes: a named block or an inline stack block.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandTarget {
    Named(String),
    Inline(Vec<BlockLine>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub line: usize,
    pub prefix: String,
    pub target: CommandTarget,
    pub params: Vec<(String, String)>,
    pub route: Option<String>,
    pub sends: Vec<(String, Option<String>)>,
}
```

#### Parsing rules for `parse_command(body: &str, line: usize) -> Result<Command>`:

After extracting the optional `prefix` and trimming leading whitespace to obtain `rest` (error `"empty command after ':'"` if empty):

1. **Non-piped named command (no `'|'` in `rest`) — exact backwards-compatible path:**
   Check the first whitespace-delimited token `first` of `rest`:
   - If `is_identifier(first)` AND `!RESERVED_WORDS.contains(&first)`:
     - Parse using the existing named-command loop: `target = CommandTarget::Named(first.to_string())`, extracting `>>@bus` / `>@bus[*expr]` routing tokens and `k=v` `params` in any order after `first`.
     - Preserves 100% of existing syntax and error messages (including `"unknown command 'foo'"` for undefined names, `"invalid command name '...'"` for malformed names, and routing anywhere after the command name).

2. **Single-stage inline DSP command (no `'|'` in `rest`, and `first` is either in `RESERVED_WORDS` OR starts with `$`, `~`, `<`, `@`):**
   - Split `rest` into whitespace-delimited tokens.
   - Strip trailing command-level bus routing tokens (`>>@bus`, `>@bus`, `>@bus*expr`) from the right using `strip_command_routing(&mut tokens, line)?`. (Note: because `first` cannot start with `">>@"` or `">@"`, at least one token always remains.)
   - Scan the remaining `tokens`: if any token starts with `">>@"` or `">@"`, return `Error::at(line, "bus routing must appear at the end of an inline command")` (checked *before* `parse_inline_first_stage` so `strip_tap` does not intercept a non-trailing route as an invalid tap name).
   - Rejoin the remaining tokens with single spaces and parse via `parse_inline_first_stage(&segment, line)?`, returning `(command_params, block_line)`:
     - Sets `params = command_params`, `target = CommandTarget::Inline(vec![block_line])`.
   - If `first` does not match Rule 1 or Rule 2 (e.g. `: -bad`, `: bad!`, `: pitch=C4` with no `|`, or `: >a`): fall through to the existing `Error::at(line, format!("invalid command name '{}'", first))`.

3. **Piped inline command (`'|'` present in `rest`):**
   - Split `rest` on `'|'`, trimming each segment. If any segment is empty, return `Error::at(line, "empty pipe segment")`.
   - On the **final** segment, split into whitespace-delimited tokens and strip trailing command-level bus routing tokens (`>>@bus`, `>@bus`, `>@bus*expr`) from the right using `strip_command_routing(&mut last_tokens, line)?`. If the final segment has no tokens left after stripping routing (e.g., `: osc | >>@verb`), return `Error::at(line, "empty pipe segment")`.
   - Before parsing any segment, scan all remaining whitespace-delimited tokens across **every** segment (all tokens of segments `0..n-1` and the remaining tokens of the final segment): if any token starts with `">>@"` or `">@"`, return `Error::at(line, "bus routing must appear at the end of an inline command")`. (This runs *before* `parse_settings` / `parse_inline_first_stage` / `parse_block_line` so non-trailing routes are caught uniformly instead of hitting `strip_tap` or `expected NAME=VALUE`, while leaving `parse_block_line` unchanged for `NAME:` / `@NAME:` blocks.)
   - Inspect **segment 0**:
     - **Case A — Leading assignment segment** (segment 0's first token contains `'='` and does not start with `$`, `~`, `<`, `@`, `>`, `:`, `&`, and `is_bare_colon(seg0).is_none()`):
       - Parse segment 0 via `parse_settings(seg0, line)?` into `command_params` (allowing all command-local builtins including `bpm`, `step`, `dur`, `tie`, `scale`, `root`, `mode`, `pitch`, `degree`, `transpose`, `amp`, and arbitrary user helper variables; `Evaluator::command_scope` enforces global-only `sr`/`ch`/`bits` and duplicate checks).
       - Parse segments `1..` via `parse_block_line` into `body: Vec<BlockLine>`.
       - No hoisting occurs on segment 1, so `: pitch=C4 | osc wave=saw pitch=$pitch+12 | gain` keeps `pitch=$pitch+12` on `osc`.
     - **Case B — Stage-0 starts with a word, signal push, feedback push, or bus read:**
       - Parse segment 0 via `parse_inline_first_stage(seg0, line)?` into `(command_params, first_line)`.
       - Parse segments `1..` via `parse_block_line` into `rest_lines`.
       - `body = [first_line, rest_lines...]`.
   - Return `Command { line, prefix, target: CommandTarget::Inline(body), params: command_params, route, sends }`.

#### Helper: `strip_command_routing(tokens: &mut Vec<&str>, line: usize) -> Result<(Option<String>, Vec<(String, Option<String>)>)>`

- Scans from the **right** of `tokens` while the last token starts with `">>@"` or `">@"`, popping each matching token and reversing the collected tokens to preserve left-to-right source order for `sends` and error reporting.
- Validates each routing token with the exact same rules as existing `parse_command`:
  - `>>@NAME`: `is_identifier(NAME)` required (rejects `>>@a*0.5` with `"invalid route '...'"`); at most one `>>@` route (`"command may have at most one '>>@bus' route"`).
  - `>@NAME` / `>@NAME*EXPR`: `is_identifier(NAME)` required, non-empty `EXPR` if `*` is present (`"empty send gain in '...'"`).
- Command-level bus routing on inline commands **must be trailing** (after the final stage). Because intra-block taps (`>tap`, `>>tap`) never start with `>@` or `>>@`, a trailing tap before a bus route (e.g., `: osc | gain >out >>@verb`) stays intact on `tokens` for `parse_block_line`.
- Any non-trailing `>>@bus` / `>@bus*expr` (e.g., `: osc >>@verb amp=0.3`, `: osc >>@verb | filter`, `: osc | filter >>@verb | gain`, `: osc | gain >>@verb >out`, `: a=1 >>@verb | osc`) is caught in Rules 2 & 3 right after `strip_command_routing` with `"bus routing must appear at the end of an inline command"`, leaving `parse_block_line` unchanged for `NAME:` / `@NAME:` blocks (where `parse_tap_suffix` already rejects `@` in tap names).

#### Helper: `parse_inline_first_stage(segment: &str, line: usize) -> Result<(Vec<(String, String)>, BlockLine)>`

Handles segment 0 of an inline `: line` (both single-stage DSP commands and non-assignment piped commands):

1. Reject `:` / `&` / bare-colon (`is_bare_colon`) just like `parse_block_line` (`"commands and slots are not allowed inside a block"`, `"colon definitions are not allowed inside a block"`).
2. If `segment` starts with `$`, `~`, `<`, `@`, or `>`: delegate directly to `parse_block_line(segment, line)?` with empty `command_params`.
3. Otherwise split into whitespace-delimited tokens, strip an optional trailing tap suffix via `strip_tap(&mut tokens, line)?`, and validate `first = tokens[0]`: if `!is_identifier(first)`, return `Error::at(line, format!("invalid block word '{}'", first))`.
4. Parse remaining tokens in `tokens[1..]`: require `NAME=VALUE` (`is_identifier(name)`, non-empty `value`, no duplicate parameter name on the stage).
5. Partition those `(name, value)` pairs depending on `first`:
   - **If `!RESERVED_WORDS.contains(&first)` (a named block):**
     - Move **all** `(name, value)` pairs into `command_params` and emit `BlockLine::Word { line, word: first, params: vec![], tap }`.
     - Thus on `: lead degree=&m amp=0.3 cutoff=800 | filter freq=$cutoff`, `cutoff=800` enters `command_scope`, visible to both `lead` and subsequent pipe stages.
   - **If `RESERVED_WORDS.contains(&first)` (a built-in DSP/stack word):**
     - Hoist any `(name, value)` where `builtin::get(&name).is_some()` AND `!(first == "osc" && name == "amp")` into `command_params`.
     - Keep all other `(name, value)` pairs on `BlockLine::Word { line, word: first, params: kept, tap }`.
     - Consequences:
       - `: osc wave=saw pitch=C4+&0 amp=&vel`: `pitch=C4+&0` hoists to `command_params` (`SeqKind::Pitch`, rests `.`, ties, slides, `transpose`; `osc` defaults `pitch` to `$pitch`); `wave=saw` and `amp=&vel` stay on `osc`, where `osc amp=` uses `SeqKind::Amp` (`0..z` -> `0.0..1.0`, `.` -> `0.0`)!
       - `: osc wave=saw degree=&m dur=0.5b | filter freq=800 | gain`: `degree=&m` and `dur=0.5b` hoist to `command_params`; `wave=saw` stays on `osc`.
       - `: osc wave=saw pitch=C4 amp=0.3 | filter freq=800 | gain` with global `amp=0.5`: `osc` scales by its explicit `0.3`, and bare `gain` scales by `$amp` (`0.5`), producing `0.15` (predictable explicit composition — omit `| gain` if scaling on `osc`, or bind `: amp=0.3 | osc ... | gain` to scale only at `gain`).
       - `: osc wave=saw pitch=C4 degree=2`: both hoist to `command_params` -> `prepare_command` reports `"'pitch' and 'degree' are mutually exclusive"`.
       - `: osc wave=saw sr=44100`: `sr` hoists to `command_params` -> `command_scope` reports `"'sr' can only be bound globally"`.
       - `: osc wave=saw bogus=1`: `bogus` stays on `osc` -> `osc::compile` reports `"unknown parameter 'bogus'"`.
       - `: lfo shape=sine rate=2 amp=0.3 | gain`: `amp=0.3` hoists to `command_params` -> bare `gain` applies `$amp` (`0.3`).

### 4.3 Compiling Inline Commands (`src/eval/evaluator.rs`)

In `Evaluator::prepare_command`:
- Resolve the `Block` to compile from `&command.target`:
  - `CommandTarget::Named(name)` -> `self.blocks.get(name).ok_or_else(|| Error::at(line, format!("unknown command '{}'", name)))?`
  - `CommandTarget::Inline(body)` -> `Block { line, name: "<inline>".to_string(), body: body.clone() }`
- Compile `block` with `BlockCompiler::new(self, &block, locals.clone(), bpm, sample_rate as f64)` — **identical path for `: my_block`, `: osc ...`, and `: a | b | c`**.
- Partition slot references by `mod_kinds` into `recipe.dsp_slots` (`SeqKind::Numeric`) and `recipe.dsp_amp_slots` (`SeqKind::Amp`), and store `recipe.dsp = Arc::new(template)`.

---

## 5. Error Handling and Edge Cases

All new errors must carry accurate line numbers (`Error::at(line, ...)`):

1. **Pipe syntax errors:**
   - Leading `|`, trailing `|`, or doubled `||` (with or without whitespace) in a block, `@bus:` block, or `: line` → parse error (`"empty pipe segment"`).
   - Final segment containing only bus routing (`: osc | >>@verb`) → parse error (`"empty pipe segment"`).
   - Non-trailing bus routing on an inline command (`: osc >>@verb amp=0.3`, `: osc >>@verb | filter`, `: osc | filter >>@verb | gain`, `: osc | gain >>@verb >out`, `: a=1 >>@verb | osc`) → parse error (`"bus routing must appear at the end of an inline command"`).
2. **Inline `: line` errors:**
   - Bare assignment `: line` with no `|` (`: pitch=C4 amp=0.3`) or malformed non-identifier (`: -bad`, `: bad!`) → parse error (`"invalid command name '...'"`).
   - Malformed segment 0 in a piped command (`: -bad | osc`, `: :foo | osc`, `: foo: | osc`) → parse error (`"invalid block word '-bad'"`, `"commands and slots are not allowed inside a block"`, `"colon definitions are not allowed inside a block"`).
   - Stack underflow on single-stage or piped inline `: lines` (`: filter freq=800`, `: osc | add`) → compile error (`"stack underflow in '...'"`).
   - Stack depth != 1 at end of inline `: line` (`: osc | osc`, `: osc >>x`) → compile error (`"a voice block must leave exactly one signal on the stack"`).
   - Piping from a `bus`-bearing named block (`: bus_synth | reverb`) → compile error (`"block 'bus_synth' contains 'bus' and cannot be called from a block"`).
   - Multiple `bus` stages in an inline `: line` (`: osc | bus | bus`) → compile error (`"a block may contain only one 'bus'"`).
   - Voice-only syntax after `| bus |` (`: osc | bus | filter track=1`, `: osc | bus | gain level=$amp`) → compile error.
   - `osc pitch=C4 sync=1` after `bus` without `sync.pitch` → compile error (`"osc sync.pitch is required after bus"`).
   - `send` before `| bus |` (`: osc | send to=@verb`) → compile error.
   - Global-only builtins (`sr`, `ch`, `bits`) in a leading assignment segment or hoisted from stage 1 (`: sr=44100 | osc`, `: osc sr=44100`) → compile error (`"'sr' can only be bound globally"`).
   - Duplicate parameters in a leading assignment segment or stage 1 (`: amp=0.2 amp=0.3 | osc | gain`, `: osc wave=saw wave=tri`) → parse/compile error.
   - Unknown parameter on a DSP word (`: osc bogus=1`) → compile error (`"unknown parameter 'bogus'"`).
   - `: sine` without a user-defined `sine:` block → compile error (`"unknown command 'sine'"`). Defining `sine:` as a user block is now allowed.
3. **Existing example, test, and doc migrations (from `: sine` removal):**
   - Migrate all 11 examples that use `: sine` (`examples/{first,patterns,voices,scales,durations,variables,selection,modulation,lfos,modular,multiline}.ln`) to the concise `: osc ...` form (omitting `wave=sine` since `sine` is the default, and adding `| gain` only where global or leading-segment `amp` is used — specifically `examples/variables.ln` line 32: `: base=D4 offset=7 pitch=$base+$offset+&0 dur=0.45b amp=~pluck*$amp/2 | osc | gain`).
   - Migrate `: sine` in existing tests (`src/score.rs`, `src/eval/tests.rs`, `tests/cli.rs`, `src/app.rs`, `src/watch.rs`):
     - Update `src/score.rs` unit tests that construct `Command { name: ... }` to use `target: CommandTarget::Named(...)` (using a representative named command such as `lead` or `foo`, and removing `"sine"` from the reserved-word rejection list).
     - Migrate `src/eval/tests.rs`, `tests/cli.rs`, `src/app.rs`, and `src/watch.rs` from `: sine ...` to `: osc ...` (using `: osc ... | gain` where global `amp=` is tested, and `: k=v ... | osc ... | gain` where command-local helper variables or `amp` shadowing are tested).
     - Replace `voice_blocks_match_the_builtin_sine` in `src/eval/tests.rs` with a test verifying exact sample-for-sample equality (`assert_eq!`) between a named voice block (`osc` + `gain`) and the equivalent inline `: osc ...` / `: osc ... | gain`.

---

## 6. Documentation & Examples

- Update `README.md`:
  - Remove `: sine` throughout (replace all `: sine` examples with concise `: osc ...`, or `: base=D4 offset=7 pitch=$base+$offset amp=$amp/2 | osc | gain` where command-local helpers/shadowing are shown, and remove `"sine"` from the reserved words prose).
  - Update the `osc` row in the DSP words table to include optional `amp` (Mod, default `1.0`, `SeqKind::Amp`, voice-lifetime-aware) and note that `wave` defaults to `sine` and `osc pitch=C4` works after `bus` when `sync` is omitted.
  - Document that `gain level=` uses `SeqKind::Amp` and bare `gain` defaults to the voice's `amp` track pre-bus (`1.0` post-bus), noting that bare `gain` reads the command's voice amp track directly while explicit `gain level=$amp` observes block-local `amp=` overrides.
  - Document `|` piping inside `NAME:` blocks, `@NAME:` bus blocks, and inline `: lines` (including single-generator `: lines`, stage-1 command-builtin hoisting, optional leading `k=v |` segment, trailing `>>@bus` / `>@bus*expr` routing, and explicit interaction between `osc amp=` and bare `| gain`).
- Migrate the 11 existing `examples/*.ln` files from `: sine` to concise `: osc ...` (adding `| gain` only where necessary).
- Add a focused, musical example `examples/inline.ln` showcasing inline `: lines`, `|`-piped instrument and `@bus:` blocks, `osc amp=`, bare `gain`, and piping a named block into inline effects.

---

## 7. Acceptance Criteria

1. **`: sine` removed & unified pipeline:**
   - `"sine"` is removed from `RESERVED_WORDS`; `: sine` without a user-defined `sine:` block returns `"unknown command 'sine'"`, and defining a user `sine:` block compiles and renders cleanly.
   - `synthesize_sine_voice` (and unused `use crate::params;` in `src/eval/render.rs`) are removed; `CommandRecipe::dsp`, `Voice::program`, and `CommandMeta::template` are non-`Option`.
   - Zero `: sine` commands remain in `examples/` or `README.md`.
   - All migrated unit tests and all CLI tests (including `shipped_examples_render_cleanly` covering all 17 examples) pass.
2. **`osc amp=`, `SeqKind::Amp`, post-bus `osc`, & bare `gain`:**
   - Unit tests in `src/dsp/osc.rs` and `src/eval/tests.rs` verify:
     - `osc` without `amp` outputs unity; `osc amp=0.25` scales output by `0.25`.
     - `osc amp=~env` extends voice lifetime (both one-shot and gated release).
     - `osc amp=&vel` and `gain level=&vel` both use `SeqKind::Amp` (`0..z` -> `0.0..1.0`, `.` -> `0.0`), including inside slide targets (`amp=~dep>(&swell*0.32)*~ahdsr`) and even when the same slot is simultaneously used as `SeqKind::Numeric` in another DSP parameter (e.g., `filter freq=200+&vel*100`).
     - `osc pitch=C4 amp=0.3` works post-bus and inside `@bus:` blocks when `sync` is omitted, while `osc pitch=C4 sync=1` post-bus without `sync.pitch` reports an error, and `osc amp=~env` / `osc amp=$amp` are rejected post-bus.
     - Bare `gain` pre-bus applies the command's voice `amp` track (including `SeqKind::Amp` slots, global `amp=`, and envelope voice lifetime), does *not* read a block-local `amp=` assignment (whereas explicit `gain level=$amp` does), and bare `gain` post-bus / in `@bus:` is unity pass-through.
     - Combining global `amp=0.5` with `: osc wave=saw pitch=C4 amp=0.3 | gain` multiplies both (`0.15`).
3. **Pipe (`|`) syntax in blocks & `@bus:`:**
   - Parser tests in `src/score.rs` and evaluator tests in `src/eval/tests.rs` verify `|`-piped lines in `NAME:` blocks and `@NAME:` bus blocks produce sample-identical output to the equivalent multi-line block, support taps/feedback/assignments/bus reads across pipes, and reject empty pipe segments (`| osc`, `osc |`, `osc | | filter`).
4. **Inline `: lines`:**
   - Unit tests verify:
     - Single-generator `: lines` (`: osc pitch=C4+&0 amp=&vel`, `: osc wave=saw degree=&m dur=0.5b >>@bus`, `: lfo shape=sine rate=2 | gain level=0.2`).
     - Piped inline `: lines` without leading assignments (`: osc wave=saw degree=&m | filter freq=800 | gain >>@verb`).
     - Piped inline `: lines` with leading assignment segment (`: degree=&m amp=&vel cutoff=900 | osc wave=saw | filter freq=$cutoff | gain >>@verb`, `: base=D4 offset=7 pitch=$base+$offset amp=~env*$amp/2 | osc | gain`, and `: pitch=C4 | osc wave=saw pitch=$pitch+12 | gain`).
     - Piping a voice-only named block into inline effects (`: lead degree=&m amp=0.3 cutoff=800 | reverb mix=0.4`).
     - Inline `| bus ... |` with unison, post-bus effects, `send`, and tail flushing.
     - Inline taps (`>x`, `>>x`), `<x` feedback, `@bus` reads, and trailing tap before bus route (`: osc | gain >x >>@verb`).
     - Slot prefixes (`:A_ osc wave=saw pitch=C4+&0 amp=&vel | filter freq=800`).
     - All error cases listed in §5 report accurate line numbers.
5. **CLI, docs, & quality checks:**
   - CLI WAV test in `tests/cli.rs` verifies end-to-end rendering of inline `: lines` and piped blocks.
   - All migrated examples plus `examples/inline.ln` render cleanly within `[-1.0, 1.0]` (verified by `shipped_examples_render_cleanly`).
   - `cargo fmt --check`, `cargo clippy --lib --bins -- -D warnings`, and `cargo test` all pass with zero warnings.
