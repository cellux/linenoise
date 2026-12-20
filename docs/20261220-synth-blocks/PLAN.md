# Composable Synthesizer Blocks, Stack DSP, LFOs, Stereo, and Effects

## 1. Objective

Add composable language and DSP building blocks to Linenoise so that a full Synth1-class synthesizer (dual oscillators with sub-oscillator, FM, ring modulation, hard sync, PWM, split-detune, noise and synced noise; LFOs; resonant saturating filters with key tracking; unison with stereo spread; and stereo post-voice effects including distortion, bitcrusher, phaser, ring modulator, compressor, EQ/tone, pan, tempo delay, and chorus/flanger) can be defined tersely as a reusable user-defined block and invoked in any pattern just like `: sine`, demonstrated end-to-end in `examples/synth1.ln`.

Scope boundaries:
- **In scope**: Synth1 Layers 1–4 (oscillators & cross-modulation, LFO modulation, voice shaping/filtering/unison, true stereo rendering & post-voice effects), plus the language primitives needed to compose them cleanly (dotted identifiers, `${name=default}` expansion, `ms` duration unit, Forth-style stack instrument blocks with `bus` voice-to-bus split, and block-calls-block reuse).
- **Out of scope**: Real-time performance features (live MIDI CC, pitch bend wheel, poly/mono/legato keyboard voice-stealing modes, chord arpeggiators) and multi-command shared effect buses; Linenoise's existing sequences, ties, slides, variables, and signal expressions cover offline sequencing, and post-voice effects run per-command.
- **Backwards compatibility**: `: sine`, all existing `.ln` scores, patterns, selections, voice/tie semantics, pattern filling, output validation, WAV export, audio playback, watch mode, and dynamic variable scopes continue to work identically (with `ch=2` now rendering true interleaved stereo instead of duplicating mono).

---

## 2. Language Extensions

### 2.1 Dotted Identifiers

Extend valid identifiers (`src/util.rs`) from `[A-Za-z0-9_]+` to dot-separated segments of `[A-Za-z0-9_]+`:

```text
ident   := segment ( '.' segment )*
segment := [A-Za-z0-9_]+
```

Rules:
- Leading `.`, trailing `.`, and consecutive `..` are rejected. Standalone `.` remains unambiguous as the selection end marker and rest literal.
- `-` remains strictly the subtraction / unary negation operator so whitespace-free expressions such as `$pitch-12` and `~env-0.5` stay unambiguous.
- Dotted identifiers are accepted uniformly everywhere identifiers are allowed: variable names (`o2.wave=saw`), parameter names (`sync.pitch=$pitch`), slot names (`&o1.notes:`), signal names (`~o1.env:`), command prefixes (`:v1.a synth1`), and block names (`synth.lead:`).
- Add a shared incremental scanner `util::scan_identifier(bytes: &[u8], start: usize) -> Option<usize>` that consumes `segment ('.' segment)*` and stops before any `.` not immediately followed by `[A-Za-z0-9_]`. Update every incremental identifier scanner in the codebase to use it: `src/score.rs`, `src/expr.rs`, `src/params.rs` (`TimedParser`), `src/signal_expr.rs`, and `src/eval.rs` (`expand`).

### 2.2 Braced Variable Expansion and Defaults (`${name}` / `${name=default}`)

Extend textual `$` variable expansion (`src/eval.rs`) with two braced forms alongside existing `$name`:

| Form | Semantics |
|---|---|
| `$name` | Unchanged: expands `name` from the current scope chain (or builtin default); error if unbound. |
| `${name}` | Identical to `$name`, delimiting the identifier from following characters. |
| `${name=default}` | If `name` is bound in the current scope chain or has a builtin default, expands `name` (leaving `default` unevaluated). Otherwise expands `default` in the current scope. |

Rules:
- Parsing scans balanced `{` and `}` so nested defaults like `${a=${b=1}}` work.
- `name` must satisfy `is_identifier`. Empty names (`${}`, `${=1}`), empty defaults (`${a=}`), and unclosed `${` are compile errors at the referencing line.
- `default` is evaluated lazily only when `name` is unbound; any `$` references inside `default` participate in normal cycle detection and evaluation backtraces.
- Because `NAME=VALUE` tokenization splits at the **first** `=`, expressions like `wave=${o2.wave=saw}` tokenize unambiguously as parameter `wave` with value `${o2.wave=saw}`.

### 2.3 Millisecond Duration Unit (`ms`)

Extend `params::Unit` (`src/params.rs`) with `Unit::Milliseconds` (`ms`, converting as `amount * 0.001` seconds). `ms` is accepted everywhere typed durations (`TimedExpr`) are accepted (`step`, `dur`, `adsr`, `slide`, `lfo period`, `delay time`/`spread`, `chorus delay`, `compress attack`/`release`, `bus tail`).

### 2.4 LFO Time-Varying Signal (`~NAME: lfo ...`)

Extend `SIGNAL_CONSTRUCTORS` in `src/score.rs` to `["adsr", "slide", "lfo"]`.

Syntax:

```text
~lfo1: lfo shape=sine rate=2hz phase=0 sync=key seed=0
~lfo2: lfo shape=rand.smooth period=1/2b sync=free seed=42
```

Parameters (all `NAME=VALUE`, parsed in the command's dynamic scope when prepared; both `&` slot references and `~` signal references are rejected inside all `lfo` arguments, matching `adsr` and `slide`):

| Parameter | Required | Type / Domain | Default |
|---|---|---|---|
| `shape` | yes | `sine`, `tri`, `saw`, `square`, `rand.step`, `rand.smooth` | — |
| `rate` | XOR `period` | Positive finite frequency in Hz (`parse_hz`): after `$` expansion, optional single trailing lowercase `hz` is stripped and the remainder is parsed as a scalar `Expr` (no `&` slots, no `~` signals), e.g. `2hz`, `2`, `1/2hz`, `$bpm/60`, `($bpm/60)hz` | — |
| `period` | XOR `rate` | Positive finite scalar `TimedExpr` (`b`, `s`, `ms`, no `&` slots); cycle frequency is `1 / period_seconds` | — |
| `phase` | no | Finite scalar `Expr` in cycles (wrapped into `[0.0, 1.0)` via `rem_euclid(1.0)`) | `0` |
| `sync` | no | `key` or `free` | `key` |
| `seed` | no | Exact integer (`i64`) scalar `Expr` for deterministic PRNG (`rand.step` / `rand.smooth`) | `0` |

Semantics:
- Setting both `rate` and `period`, or neither, is a compile error. Unknown parameters or duplicates are compile errors.
- Output range is bipolar `[-1.0, 1.0]` for all shapes:
  - `sine`: `sin(2π·p)`
  - `tri`: `4p` on `[0, 0.25)`, `2 - 4p` on `[0.25, 0.75)`, `4p - 4` on `[0.75, 1.0)`
  - `saw`: `2p - 1` (rising ramp from `-1` to `+1`)
  - `square`: `+1.0` for `p < 0.5`, `-1.0` for `p >= 0.5`
  - `rand.step`: piecewise-constant uniform random value in `[-1.0, 1.0]` per integer cycle `c = floor(total_cycles) as i64`, computed deterministically from `(seed, c)` via SplitMix64 (`util::hash_unit_bipolar(seed, c)`) so evaluation at any time `t` is O(1) and stateless.
  - `rand.smooth`: cosine-interpolated (`0.5 - 0.5 * cos(π·frac)`) transition between `rand.step(seed, c)` and `rand.step(seed, c + 1)` over each cycle.
- Timing:
  - `sync=key` (voice context): `total_cycles = phase + elapsed_voice_seconds * freq`. Does not reset on tied notes.
  - `sync=free` (voice context) or any `lfo` in post-`bus` context: `total_cycles = phase + (score_sample as f64 / sr) * freq`, where `score_sample` is the sample offset from the start of the selected render (`0` at the beginning of the score or immediately after the last `/` selection marker, so selected intervals remain identical to standalone scores while free-running LFOs stay phase-continuous across overlapping voices and sequential selected patterns).
  - Lifetime: `lfo` signals never extend voice lifetime on their own.
  - Using `<` or `>` slide syntax on an `lfo` signal is a compile error.
- `lfo` works in all existing modulatable parameters (`pitch`, `transpose`, `amp`) on `: sine` as well as in modulatable DSP parameters inside user-defined blocks.

---

## 3. User-Defined Instrument & DSP Blocks (`name:`)

### 3.1 Block Syntax and Parsing (`src/score.rs`)

Bare `NAME:` lines—currently rejected as reserved—now define reusable stack blocks:

```text
synth1:

# Optional blank line(s) and comments allowed between header and first body line.
osc wave=${o2.wave=saw} pitch=$pitch+${o2.semi=0} sync=${sync=0} sync.pitch=$pitch
dup
osc wave=${o1.wave=saw} pitch=$pitch pw=${pw=0.5} detune=${detune=0} fm=${fm=0}
swap
mix balance=${osc.mix=0.5}
filter type=${filter.type=lp24} freq=${cutoff=2000} q=${filter.q=0.7071} drive=${filter.drive=0} track=${filter.track=0}
gain level=$amp
bus unison=${unison=1} detune=${u.detune=0} spread=${u.spread=0} phase=${u.phase=0} transpose=${u.transpose=0}
distort type=${fx.type=soft} drive=${drive=0} cutoff=${fx.cutoff=12000} level=${fx.level=1}
eq freq=${eq.freq=1000} gain=${eq.gain=0} q=${eq.q=1} tone=${eq.tone=0}
pan pos=${pan=0}
delay type=${del.type=pingpong} time=${del.time=3/8b} spread=${del.spread=0s} feedback=${del.fb=0} tone=${del.tone=0} mix=${del.mix=0}
chorus voices=${cho.voices=2} delay=${cho.delay=10ms} depth=${cho.depth=0} rate=${cho.rate=0.5} feedback=${cho.fb=0} level=${cho.level=0}
```

Parsing rules:
1. Preserve `src/score.rs`'s existing `colon < equals` classification for top-level lines not starting with `:`:
   - Head starts with `&`: sequence slot (`Statement::Slot`).
   - Head starts with `~`: time-varying signal (`Statement::Signal`).
   - Otherwise, if the trimmed remainder after `:` is **empty**, parse as a block header `NAME:`. If non-empty (e.g. `0: 0123`, `foo: 1`), preserve the existing `"bare colon definition"` syntax error.
2. `NAME` must satisfy `is_identifier` and must not collide with reserved built-in command or DSP/stack word names: `sine`, `bus`, `dup`, `drop`, `swap`, `over`, `rot`, `add`, `sub`, `mul`, `mix`, `gain`, `osc`, `filter`, `distort`, `crush`, `phaser`, `ringmod`, `compress`, `eq`, `pan`, `delay`, `chorus`.
3. **Delimitation**:
   - After `NAME:`, zero or more blank lines and `#` comment lines are skipped before the first body statement.
   - Once the first body statement has been read, the block continues across consecutive non-blank lines (`#` comments do not end the block; trailing-backslash line continuations work identically to top-level statements) until the next blank line, selection marker (`/` or `.`), or EOF.
   - If EOF, a selection marker, or a top-level `:`, `&...`, `~...`, or `other:` line is encountered before any body statement, report a parse error (`"empty block definition"`).
4. **Allowed body statements**:
   - Local helper assignment line: one or more `NAME=VALUE` tokens (same syntax as settings lines). Score/timing builtins (`sr`, `ch`, `bits`, `bpm`, `step`, `scale`, `root`, `mode`, `dur`, `tie`, `degree`) are forbidden on block-local assignment lines (compile error naming the builtin), so block-local assignments are strictly synth helper variables and a stray `foo:\n\nbpm=120` fails clearly rather than silently swallowing global tempo settings.
   - Word invocation line: `WORD [NAME=VALUE ...]` where `WORD` satisfies `is_identifier` and every argument is `NAME=VALUE` (duplicate parameter names on one word line are an error).
   - Lines starting with `:`, `&`, `~`, or containing a bare colon definition are rejected inside a block body.
5. **Placement, scoping & validation timing**:
   - Block definitions are global only and must appear before the first pattern or after a blank line (never inside an open pattern).
   - Like slots and signals, a block definition marks `seen_music = true` (so `sr`, `ch`, `bits` must appear before it).
   - Redefining a block name between patterns replaces the definition for later patterns only.
   - Block bodies, word resolution, stack depth, and recursion are validated **lazily when invoked by a `: BLOCK ...` command** (consistent with Linenoise's lazy slots, signals, and variables, allowing forward references between helper blocks and redefinition before use).

### 3.2 Invocation in Patterns (`:[PREFIX] BLOCKNAME [NAME=VALUE ...]`)

- `score::parse` accepts any valid identifier as `Command.name` (removing the hardcoded `COMMANDS = &["sine"]` check at parse time). The evaluator resolves `"sine"` to the built-in sine generator and any other name to the current block definition table (reporting `"unknown command '<name>'"` at the command line if undefined).
- All standard Linenoise command builtins (`bpm`, `step`, `scale`, `root`, `mode`, `pitch`, `degree`, `transpose`, `amp`, `dur`, `tie`) are accepted on `: BLOCKNAME ...` commands, along with arbitrary caller parameters (`cutoff=...`, `o2.wave=...`, etc.) installed left-to-right into `command_scope()`.
- Command prefixes (`:v1 synth1 ...`) apply to every `&slot` reference evaluated during command preparation—both in standard builtins and in any pre-`bus` DSP parameter expression inside the invoked block and any sub-blocks it calls.
- Command `amp` is **not** multiplied into a block's output automatically; a block applies amplitude explicitly (e.g., via `gain level=$amp`).

### 3.3 Stack Discipline, `bus` Split, and Block-Calls-Block

Every item on the audio stack is a **stereo audio stream** (`(f64, f64)` per sample).

- **Static stack checking**: Every built-in word has a fixed stack effect `( pops -- pushes )` determined purely by its word name and which stack-consuming parameter keys are written (not their runtime values):
  - `osc`: `( -- sig )` when `fm` is omitted; `( mod -- sig )` when `fm=` is written (even if its value evaluates to `0` or `wave=noise`).
  - `dup`: `( a -- a a )`
  - `drop`: `( a -- )`
  - `swap`: `( a b -- b a )`
  - `over`: `( a b -- a b a )`
  - `rot`: `( a b c -- b c a )`
  - `add`, `sub`, `mul`, `mix`: `( a b -- out )`
  - `gain`, `filter`, `distort`, `crush`, `phaser`, `ringmod`, `compress`, `eq`, `pan`, `delay`, `chorus`: `( sig -- out )`
  - `bus`: requires stack depth `== 1` entering `bus`, and sets post-`bus` starting stack depth to `1`.
- **Voice-only block** (zero `bus` statements):
  - When invoked as a top-level `: BLOCK ...` command, stack starts at `0` and must end at `1`. Each untied note voice runs the block independently and sums directly into the pattern mix.
- **Voice + Bus block** (exactly one `bus` statement):
  - More than one `bus` statement in one block is a compile error.
  - Pre-`bus` statements start at depth `0` and must end at depth `1` (per-voice output).
  - `bus` sums all active voices (including unison sub-voices) of that command into one stereo bus stream at depth `1`.
  - Post-`bus` statements start at depth `1` and must end at depth `1` (command's final stereo output).
- **Block-calls-block (Forth-word reuse)**:
  - Inside a block, a word matching a defined block name invokes that block as a subroutine against the caller's live stack.
  - A subroutine call pushes a fresh child local scope (chained to the caller's scope) populated left-to-right with any `NAME=VALUE` arguments on the call line. Subroutine call arguments enforce `builtin::check_local_binding` (rejecting `sr`, `ch`, `bits`) as well as rejecting score/timing builtins (`bpm`, `step`, `scale`, `root`, `mode`, `dur`, `tie`, `degree`).
  - Calling a block that contains `bus` (directly or transitively) from inside another block is a compile error.
  - Direct or indirect recursive block calls are detected during block expansion/compilation and rejected as a compile error naming the cycle.
  - Any stack underflow or non-`1` final stack depth (at `bus` or end of a top-level command) is a compile error naming the offending line.

### 3.4 Voice Bindings (`$pitch`, `$amp`), Slots, Signals, and Lifetime inside Blocks

1. **Command-line scope vs. block base scope**:
   - On `: BLOCK ...`, caller bindings are installed left-to-right into `command_scope()` using existing `: sine` semantics (so caller-side helpers such as `: synth1 pitch=C4 transpose=12 x=$pitch+7` still see raw `C4`, and `: synth1 amp=0.5 half=$amp/2` still sees `0.5`).
   - From `command_scope()`, the command prepares two compiled per-voice signal tracks identically to `: sine`:
     - **Voice pitch track**: `Add(base_pitch_track, transpose_track)`, where `base_pitch_track` comes from `degree` (via `scale`/`root`/`mode`), explicit `pitch`, or default `A4` (`69.0`), and `transpose_track` comes from `transpose` (default `0.0`). Keeping them as separate summed components preserves independent tied-rest holding (a tied rest in `pitch` holds previous pitch while `transpose` updates, and vice versa).
     - **Voice amp track**: compiled from command `amp` (default `1.0`) using `SeqKind::Amp` (`0..z` → `0.0..1.0`, `.` → `0.0`).
   - The block executes in a **block base scope** chained on top of `command_scope()` where `pitch` and `amp` are bound to synthetic internal signal references pointing to those compiled tracks (e.g., internal `RawSignalExpr::VoicePitch` / `RawSignalExpr::VoiceAmp` produced when expanding those synthetic bindings, never writable directly by user syntax).
   - Inside pre-`bus` statements:
     - `$pitch` and `$amp` may appear in **any** pre-`bus` modulatable expression (including `osc pitch=$pitch+7`, `filter freq=200+$pitch*10`, `gain level=$amp`, `gain level=$amp*~aenv`, local helper variables `p=$pitch-12`, and sub-block call arguments `my_osc p=$pitch+7`).
     - A block-local assignment line may shadow `pitch` or `amp` with normal local-scope shadowing.
     - Using `$pitch` or `$amp` inside a slide target (`~s<$pitch`, `~s<$amp`), in any **Scalar** parameter (e.g. `bus detune=$pitch`, `osc phase=$pitch`), or in any **post-`bus`** statement is a compile error.
2. **Command-level rest detection & ties**:
   - Rest steps are determined identically to `: sine`: a step is a rest when the command's `pitch`, `degree`, or `transpose` resolves to `.` (a rest).
   - Tied notes update scalar/slot controls and slide targets across all per-voice DSP parameters without resetting oscillator phases, filter state, envelopes, or `sync=key` LFOs—matching `: sine`.
3. **Slots & eager validation in DSP parameters**:
   - Command natural note count (`CommandRecipe::note_count`) is the maximum length over all `&slots` referenced by command builtins (`pitch`, `degree`, `transpose`, `amp`, `step`, `dur`, `tie`) AND all `&slots` referenced by pre-`bus` DSP expressions.
   - Slot character mapping:
     - Command `amp` (including when accessed via `$amp`) uses `SeqKind::Amp` (`0..z` → `0.0..1.0`, `.` → `0.0`).
     - All direct `&slot` references in DSP parameters (such as `osc pitch`, `osc sync.pitch`, `filter freq`, `q`, `pw`, `fm`, `balance`, `gain level=&x`, etc.) use base-36 numeric `SeqKind::Numeric` (`0..z` → `0..35`, rejecting `.`). Note literals (`C4`, `F#3`) are recognized only in `osc pitch` and `osc sync.pitch`, and rejected in non-pitch parameters.
   - Referencing `&slot`, `~adsr`, or `~slide` in any **post-`bus`** parameter is a compile error. `~lfo` signals are allowed in post-`bus` modulatable parameters and run continuously from score time zero.
   - **Eager scalar validation**: `ResolvedSignal::validate_scalars_at` runs on every pre-`bus` DSP `Mod` expression at every materialized step (including rest and zero-sample steps) and once on every post-`bus` DSP `Mod` expression, so `1/0`, `1/&zero`, or non-finite scalar subexpressions always fail compilation deterministically.
4. **Voice lifetime**:
   - A voice's gate time is `last.onset_seconds + last.dur_seconds - first.onset_seconds` (unchanged).
   - A voice's rendered end is `gate + max(release)` over all `adsr` envelopes referenced in pre-`bus` `gain` statements' `level` expressions (including any `adsr` envelopes brought in via `$amp`). If no pre-`bus` `gain` references an `adsr` envelope, voice end equals `gate` (an unused command `amp=~env` does not extend voice lifetime).
   - Envelopes in other pre-`bus` parameters (e.g. `filter freq`, `osc pw`, `osc fm`, `osc pitch`) keep evaluating through the voice's lifetime without independently extending it.

---

## 4. Built-in DSP Primitives (Synth1 Layers 1–4)

### Parameter Policy (Scalar vs. Modulated, Clamp vs. Error)

- **Scalar** parameters are evaluated once per command preparation (no `~` signals, no `&` slots, no `$pitch`/`$amp`). Every out-of-domain value on a Scalar parameter is a **compile error**.
- **Mod** parameters accept a full `SignalExpr` (scalars, `&slots` pre-`bus`, `~adsr`/`~slide` pre-`bus`, `$pitch`/`$amp` pre-`bus`, `~lfo` anywhere, arithmetic `+ - * /`, unary signs, parens).
  - **Runtime/compile errors**: division by zero, non-finite values (`NaN`, `±inf`), `delay feedback` outside `[0.0, 0.99]`, `phaser`/`chorus` `feedback` outside `[-0.95, 0.95]`, and `filter track=` written anywhere in post-`bus` (rejected statically even if `track=0`).
  - **Clamped smoothly at evaluation time**: all other bounded `Mod` parameters listed with a clamp range below clamp out-of-range modulated values so LFO/envelope modulation never aborts a render.
- Unknown or duplicate parameter names on any built-in word are compile errors.

### 4.1 Stack & Utility Words

| Word | Stack Effect | Parameters | Semantics |
|---|---|---|---|
| `dup` | `( a -- a a )` | none | Duplicate top of stack |
| `drop` | `( a -- )` | none | Discard top of stack |
| `swap` | `( a b -- b a )` | none | Swap top two items |
| `over` | `( a b -- a b a )` | none | Copy second item to top |
| `rot` | `( a b c -- b c a )` | none | Rotate top three items |
| `add` | `( a b -- a+b )` | none | Channel-wise sum |
| `sub` | `( a b -- a-b )` | none | Channel-wise difference (`a - b`) |
| `mul` | `( a b -- a*b )` | none | Channel-wise product (Ring Modulation) |
| `mix` | `( a b -- out )` | `balance` (Mod, default `0.5`, clamped `[0, 1]`) | `(1 - bal) * a + bal * b` |
| `gain` | `( a -- out )` | `level` (Mod, default `1.0`, unclamped finite) | Channel-wise `a * level` |

### 4.2 Oscillator (`osc`) — Layer 1

- **Stack effect**: `( -- sig )` if `fm` is omitted; `( mod -- sig )` if `fm=` is present (including when `fm` evaluates to `0` or `wave=noise`, in which case the modulator is popped and ignored).
- **Output**: mono signal placed identically on `(L, R)`. When `fm` pops a stereo modulator, `mod_mono = 0.5 * (mod.L + mod.R)`.

| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `wave` | Scalar enum | `sine` (default), `tri`, `saw`, `pulse`, `noise` | Oscillator waveform |
| `pitch` | Mod (pitch, note literals allowed) | default `$pitch` (error if omitted post-`bus`); MIDI clamped `[0, 127]` at freq conversion | Frequency `440 * 2^((midi - 69)/12)` |
| `pw` | Mod | default `0.5`, clamped `[0.01, 0.99]` | Pulse width for `pulse`; ignored for other waves |
| `detune` | Mod | default `0`, clamped `>= 0` (semitones) | Synth1 Osc 1 split-detune: runs two phase-coupled internal sub-oscillators at `pitch + detune/2` and `pitch - detune/2`, summed at `0.5` each |
| `phase` | Scalar | finite number (cycles, wrapped `[0, 1)`) or `free`; default `0` | Initial phase at voice start |
| `fm` | Mod (optional; presence pops stack) | finite modulation index (cycles of phase modulation) | Thru-zero phase modulation: `effective_phase = (phase + fm * mod_mono).rem_euclid(1.0)` (applied to both split-detuned sub-oscillators) |
| `sync` | Mod | default `0` | Non-zero enables hard sync |
| `sync.pitch` | Mod (pitch, note literals allowed) | default `$pitch` (error if omitted post-`bus`); MIDI clamped `[0, 127]` | Master ramp pitch for hard sync |
| `seed` | Scalar int | exact `i64`, default `0` | Deterministic PRNG seed for `noise` and `phase=free` |

Exact DSP details:
- **Modulated `detune` continuity**: Always maintain both internal sub-oscillator phases `(phase_hi, phase_lo)` initialized identically to the voice's initial phase. When `detune == 0`, both advance identically at `freq / sr`; when `detune` modulates smoothly from `0` to `> 0`, they diverge continuously with zero phase discontinuity.
- **Waveforms & anti-aliasing**:
  - `sine`: `sin(2π·p)`.
  - `saw`: `2p - 1` minus 2-tap quadratic PolyBLEP at `p = 0` (step `-2`).
  - `pulse`: bipolar `+1.0` on `[0, pw_eff)` and `-1.0` on `[pw_eff, 1.0)`, plus PolyBLEP at `0` (step `+2`) and minus PolyBLEP at `pw_eff` (step `-2`).
  - `tri`: base triangle (`4p` on `[0, 0.25)`, `2 - 4p` on `[0.25, 0.75)`, `4p - 4` on `[0.75, 1.0)`) with 2-tap **PolyBLAMP** slope-discontinuity corrections at `p = 0.25` (slope change `-8`) and `p = 0.75` (slope change `+8`). (Using PolyBLAMP rather than a leaky-integrated square guarantees exact behavior under thru-zero FM and hard sync.)
  - **Edge guards**: Let `dt = freq / sr`. PolyBLEP and PolyBLAMP are applied only when `0.0 < dt < 0.5`; when `dt >= 0.5` (e.g. low-`sr` test fixtures), evaluate the naive waveform directly. For `pulse`, when `dt < 0.49`, clamp `pw_eff = pw.clamp(dt.max(0.01), (1.0 - dt).min(0.99))` so the two PolyBLEP transitions never overlap. Together these guards ensure `saw`, `pulse`, and `tri` stay strictly within `[-1.0, 1.0]`.
- **Hard sync**: When `sync != 0`, an internal master phase advances by `dt_master = midi_to_freq(sync.pitch) / sr`. Whenever the master phase wraps (`>= 1.0`), `frac = (master_phase - 1.0) / dt_master`, master phase wraps by `-1.0`, and each sub-oscillator phase resets to `(frac * dt_sub).rem_euclid(1.0)` (subsample-accurate reset). For `wave=noise`, master phase wrap resets the voice's noise PRNG state back to its initial seed, reproducing Synth1's repeating resonant synced noise.
- **PRNG seeding**: Both `noise` and `phase=free` derive their initial 64-bit PRNG state deterministically via SplitMix64 from the 4-tuple `(seed, voice_index, unison_index, osc_node_index)` (where `osc_node_index` is the 0-based index of that `osc` instruction in the compiled block), preventing seed collisions across dual oscillators, unison sub-voices, and separate notes while remaining 100% reproducible.

### 4.3 Resonant Filter (`filter`) — Layer 3

- **Stack effect**: `( sig -- out )` (processes L and R channels with independent filter state sharing the same cutoff/`q`/`drive` parameters).

| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `type` | Scalar enum | `lp12`, `lp24` (default), `hp12`, `bp12` | Filter topology |
| `freq` | Mod | default `2000` (Hz); clamped `[20.0, 0.45 * sr]` after key tracking | Cutoff / center frequency |
| `q` | Mod | default `0.7071` (`1/sqrt(2)`), clamped `[0.5, 20.0]` | Resonance Q factor |
| `drive` | Mod | default `0`, clamped `[0.0, 1.0]` | Filter saturation drive |
| `track` | Mod (pre-`bus` only) | default `0`, unclamped finite ratio (writing `track=` post-`bus` is a static compile error) | Keyboard tracking: `effective_freq = freq * 2^(((voice_midi - 60.0) / 12.0) * track)` before clamping to `[20.0, 0.45 * sr]` |

Exact DSP details:
- Implemented as a **Zero-Delay Feedback (TPT / Cytomic) State-Variable Filter** (`g = tan(π * fc / sr)`):
  - Single-stage topologies (`lp12`, `hp12`, `bp12`): `k = 1.0 / q` (spans Butterworth flat `Q = 0.7071` at default up to `Q = 20.0`). Optional `drive > 0` applies `saturate(y, drive)` to the stage output.
  - Cascaded 24 dB/oct topology (`lp24`): two TPT-SVF low-pass stages in series, each with `k_stage = 1.0 / q.sqrt()` (each stage spans `Q_stage = 0.7071` to `4.472`, matching single-stage peak resonance `Q_stage^2 = q` without `Q^2` blowup while delivering a punchy resonant 24 dB/oct low-pass response). Optional `drive > 0` applies `saturate(y1, drive)` between stage 1 and stage 2.
  - Saturation curve `saturate(x, d)`: let `a = 8.0 * d`. If `a < 1e-6`, return `x`; else return `tanh(a * x) / tanh(a)` (C^∞ continuous at `d = 0` since `lim_{a->0} tanh(ax)/tanh(a) = x`).

### 4.4 Voice-to-Bus Split & Unison (`bus`) — Layer 3

- **Stack effect**: closes per-voice section (asserting depth `1`), sums all active voices & unison sub-voices into stereo, opens post-`bus` section at depth `1`.

| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `unison` | Scalar int | integer in `[1, 16]`, default `1` | Number of unison sub-voices per note |
| `detune` | Scalar num | `>= 0` (semitones), default `0` | Symmetric pitch spread across the `N` sub-voices: `u_k * detune / 2` where `u_k = 0` for `N == 1`, else `2*k/(N-1) - 1` |
| `spread` | Scalar num | `[-1.0, 1.0]`, default `0` | Stereo pan spread: sub-voice `k` is panned to `p_k = u_k * spread` |
| `phase` | Scalar num | finite (cycles), default `0` | Initial phase offset added to all `osc` instances in sub-voice `k`: `k * phase / N` |
| `transpose` | Scalar num | finite (semitones), default `0` | Relative pitch shift added to unison sub-voices `k >= 1` (leaving root sub-voice `k == 0` unshifted, matching Synth1's Unison Pitch) |
| `tail` | Scalar duration | finite `TimedExpr >= 0s`, default `10s` | Maximum post-voice tail duration for post-`bus` effects |

Unison pan law and gain scaling:
- Each sub-voice `k` uses the **unity-preserving stereo balance law** at `p_k = u_k * spread`:
  - `θ_k = (p_k + 1.0) * (π / 4.0)`
  - `l_gain_k = (cos(θ_k) * SQRT_2).min(1.0)`
  - `r_gain_k = (sin(θ_k) * SQRT_2).min(1.0)`
- Each sub-voice is scaled by `1.0 / (N as f64)` before summing into the bus.
- Guarantees:
  - At `unison=1, spread=0`: `l_gain = 1.0, r_gain = 1.0`, scale `1.0` → exact unity gain.
  - For any `unison=N` and any `spread in [-1, 1]`: `l_gain_k <= 1.0` and `r_gain_k <= 1.0`, so `|L_sum| <= 1.0` and `|R_sum| <= 1.0` whenever each sub-voice stays in `[-1.0, 1.0]`.
- Unison `detune` and `transpose` offset the sub-voice's effective `$pitch` seen by all `osc` and `filter track=` nodes inside that sub-voice.

Effect tail termination:
- Let `active_end = max(max_voice_end_sample, logical_end_sample)`.
- Post-`bus` processing always runs through at least `active_end`.
- If `tail > 0s` and there are post-`bus` statements, continue feeding `(0.0, 0.0)` into the post-`bus` chain after `active_end` up to `max_end = active_end + round(tail_seconds * sr)`:
  - Let `max_chain_delay_samples` be the sum of maximum delay lengths across all delay-bearing post-`bus` effects (for each `delay`, `max(left_delay_samples, right_delay_samples)`; for each `chorus`, `ceil(delay_samples * 1.45)`).
  - Required quiet window: `quiet_samples = max(round(0.1 * sr), max_chain_delay_samples)`. (This ensures a short note feeding a long delay—e.g. a 50 ms pluck into a 500 ms delay—never terminates before delayed echoes emerge.)
  - Stop once BOTH channels have remained within `[-1e-5, 1e-5]` (`-100 dB`) for `quiet_samples` consecutive samples, or when `max_end` is reached.
  - Trim trailing silent samples after the last sample exceeding `1e-5`, keeping at least `active_end`.

### 4.5 Post-Voice / Stereo Effects — Layer 4

All effects have stack effect `( sig -- sig )` and operate natively on stereo `(L, R)`. They may be used after `bus` (per-command bus with automatic tail extension) or before `bus` (per-voice, ending with the voice).

#### `distort` — Distortion (Synth1 `a.d.1`, `a.d.2`, `d.d.`)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `type` | Scalar enum | `asym`, `soft` (default), `hard` | Waveshaper curve (see below) |
| `drive` | Mod | clamped `[0.0, 1.0]`, default `0` | `0` bypasses the waveshaper only (`cutoff` and `level` still apply) |
| `cutoff` | Mod | Hz, clamped `[20.0, 0.45 * sr]`, default `20000` | Post-waveshaper 1-pole low-pass cutoff |
| `level` | Mod | clamped `>= 0`, default `1` | Output gain |

Waveshaper curves (all C^0/C^∞ continuous at `drive = 0`):
- Let `d = drive.clamp(0.0, 1.0)` and `a = 20.0 * d`.
- `asym`: if `a < 1e-6`, `y = x`; else `y = tanh(a * (x + 0.15 * d * x^2)) / tanh(a)`, followed by a 1-pole DC blocker (`R = (1 - 2π*20/sr).clamp(0.0, 0.9999)`) blended proportionally with `d` (or active whenever `d > 0`, where DC offset vanishes smoothly as `d -> 0`).
- `soft`: if `a < 1e-6`, `y = x`; else `y = tanh(a * x) / tanh(a)`.
- `hard`: `g = 1.0 + 19.0 * d`; `y = (g * x).clamp(-1.0, 1.0)`.

#### `crush` — Bit Crusher / Decimator (Synth1 `deci`)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `rate` | Mod | Hz, clamped `[1.0, sr]`, default `sr` | Sample-and-hold decimation rate |
| `bits` | Mod | clamped `[1.0, 24.0]`, default `16` | Quantization depth: `steps = 2^(bits - 1)`, `round(x * steps) / steps` |
| `mix` | Mod | clamped `[0.0, 1.0]`, default `1` | Dry/wet blend `(1 - mix) * dry + mix * wet` |

#### `phaser` — Multi-Stage Phaser (Synth1 `ph.1` / `ph.2` / `ph.3` / `ph.4`)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `stages` | Scalar int | `{1, 2, 4, 6}`, default `4` | Cascaded 1st-order all-pass stages per channel |
| `depth` | Mod | clamped `[0.0, 1.0]`, default `0.5` | LFO sweep depth |
| `rate` | Mod | Hz, clamped `>= 0`, default `0.5` | Internal sine LFO rate |
| `feedback` | Mod | **error** outside `[-0.95, 0.95]`, default `0` | Feedback from final all-pass stage back into input |
| `mix` | Mod | clamped `[0.0, 1.0]`, default `0.5` | Dry/wet blend |
| `freq.min` | Scalar num | Hz, `[20.0, 0.45 * sr]`, default `200` | Lower sweep frequency |
| `freq.max` | Scalar num | Hz, `[freq.min, 0.45 * sr]`, default `4000` (error if `< freq.min`) | Upper sweep frequency |

Exact phaser sweep:
- Left LFO phase `p_L` advances by `rate / sr`; Right LFO phase is `p_R = (p_L + 0.25) % 1.0` (90° quadrature stereo spread).
- For each channel, `lfo_01 = 0.5 * (1.0 + sin(2π * p)) * depth` and `fc = min_freq * (max_freq / min_freq).powf(lfo_01)`.
- 1st-order all-pass coefficient: `t = tan(π * fc / sr)`, `a = (t - 1.0) / (t + 1.0)`.

#### `ringmod` — Ring Modulator FX (Synth1 `r.m.`)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `freq` | Mod | Hz, clamped `>= 0`, default `440` | Built-in sine oscillator frequency |
| `mix` | Mod | clamped `[0.0, 1.0]`, default `0.5` | `(1 - mix) * in + mix * (in * sin(2πφ))` |

#### `compress` — Stereo-Linked Compressor (Synth1 `comp`)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `threshold` | Mod | dBFS, clamped `<= 0.0`, default `-12` | Compression threshold |
| `ratio` | Mod | clamped `>= 1.0`, default `4` | Compression ratio (`1` = no compression) |
| `attack` | Scalar duration | `TimedExpr >= 0s`, default `10ms` | 1-pole envelope attack time constant (`exp(-1 / (attack * sr))`, `0` when `attack == 0`) |
| `release` | Scalar duration | `TimedExpr >= 0s`, default `100ms` | 1-pole envelope release time constant |
| `level` | Mod | clamped `>= 0`, default `1` | Linear makeup gain |

Stereo-linked peak detection `peak = max(|L|, |R|)` drives a single gain reduction envelope applied identically to L and R.

#### `eq` — 1-Band Parametric EQ & Tone Filter (Synth1 EQ)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `freq` | Mod | Hz, clamped `[20.0, 0.45 * sr]`, default `1000` | Peaking filter center frequency |
| `gain` | Mod | dB, clamped `[-24.0, 24.0]`, default `0` | Peaking boost/cut (`0` = bypass) |
| `q` | Mod | clamped `[0.1, 20.0]`, default `1` | Peaking filter Q factor (RBJ peaking biquad, Direct Form II Transposed) |
| `tone` | Mod | clamped `[-1.0, 1.0]`, default `0` | Cut-only complementary 1-pole tilt filter at `fc = min(1000.0, 0.4 * sr)`: split via 1-pole LP (`alpha = 1 - exp(-2π*fc/sr)`) and `hp = x - lp`; output `lp * (1 - t.max(0)) + hp * (1 + t.min(0))` (exact bypass at `0`, LPF at `-1`, HPF at `+1`, gain never exceeds `1.0`) |

#### `pan` — Stereo Pan (Synth1 Pan L-R)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `pos` | Mod | clamped `[-1.0, 1.0]`, default `0` | Unity-preserving stereo balance law: `θ = (pos + 1.0) * (π / 4.0)`, `L_out = L * (cos(θ) * SQRT_2).min(1.0)`, `R_out = R * (sin(θ) * SQRT_2).min(1.0)` (exact `(1, 1)` at `0`, `(1, 0)` at `-1`, `(0, 1)` at `+1`, never amplifies above `1.0`) |

#### `delay` — Tempo Delay (Synth1 `ST` / `X` / `PP`)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `type` | Scalar enum | `stereo` (default), `cross`, `pingpong` | `stereo`: L→L, R→R; `cross`: L→R, R→L cross-feedback; `pingpong`: mono input `0.5*(L+R)` fed to L delay line, feedback alternates L→R→L |
| `time` | Scalar duration | `TimedExpr` in `[0.1ms, 10s]`, default `0.5b` | Base delay time (tempo-synced with `b` or absolute with `s`/`ms`) |
| `spread` | Scalar duration | `TimedExpr` with `|spread| <= 5s`, default `0s` | Asymmetric stereo offset: if `> 0`, R delay is `time + spread`; if `< 0`, L delay is `time + |spread|` |
| `feedback` | Mod | **error** outside `[0.0, 0.99]`, default `0` | Feedback gain |
| `tone` | Mod | clamped `[-1.0, 1.0]`, default `0` | Cut-only complementary 1-pole LPF/HPF inside the feedback path (identical to `eq tone`, so feedback gain never exceeds `feedback`) |
| `mix` | Mod | clamped `[0.0, 1.0]`, default `0` | Dry/wet blend `(1 - mix) * dry + mix * wet` |

Each delay line clamps effective delay length to `>= 1.0` sample (linear interpolation for fractional sample delays) so zero-delay feedback loops cannot occur at low `sr`.

#### `chorus` — Multi-Voice Chorus / Flanger (Synth1 Chorus/Flanger)
| Parameter | Kind | Domain / Default | Semantics |
|---|---|---|---|
| `voices` | Scalar int | integer in `[1, 4]`, default `2` | Number of modulated delay taps |
| `delay` | Scalar duration | `TimedExpr` in `[0.1ms, 50ms]`, default `10ms` | Central delay time (short = flanger, long = chorus) |
| `depth` | Mod | clamped `[0.0, 1.0]`, default `0` | LFO modulation depth (`±0.45 * depth * delay` around `delay`, clamped `>= 1.0` sample with linear fractional interpolation) |
| `rate` | Mod | Hz, clamped `>= 0`, default `0.5` | LFO rate |
| `feedback` | Mod | **error** outside `[-0.95, 0.95]`, default `0` | Feedback from averaged wet taps back into delay input |
| `level` | Mod | clamped `[0.0, 1.0]`, default `0` | Wet level added to dry (`dry + level * wet_avg`) |

Stereo tap distribution:
- `voices == 1`: tap 0 has LFO phase `0.0`, panned center `(1.0, 1.0)`.
- `voices == N` (`2..=4`): tap `k` (`0..N-1`) has LFO phase `k / N` (cycles) and stereo pan position `u_k = 2*k/(N-1) - 1` using the unity-preserving stereo balance law, summed and divided by `N`.

---

## 5. True Stereo Rendering & Output Pipeline

### 5.1 `Render` Buffer Representation

Update `eval::Render` (`src/eval.rs`):
- `samples: Vec<f64>` stores **channel-interleaved** samples of length `frame_count * channels as usize`:
  - `ch=1`: `[m0, m1, ...]` where each mono sample is `0.5 * (L + R)`.
  - `ch=2`: `[L0, R0, L1, R1, ...]` (true stereo).
- Pattern and score mixing operate on stereo `Vec<[f64; 2]>` buffers (`sine` writes `(s, s)`).
- After mixing all selected patterns into the score's stereo buffer, convert to `ch=1` (`0.5 * (L + R)`) or `ch=2` (interleaved `[L, R]`), and validate every output sample is finite and within `[-1.0, 1.0]`. Compile fails with the existing range diagnostic if any sample exceeds `[-1.0, 1.0]`.

### 5.2 WAV & Playback Updates

- `src/wav.rs`: write each interleaved sample in `render.samples` directly (removing the old `if render.channels == 2` duplication loop).
- `src/playback.rs`:
  - Compute `frame_count = render.samples.len() / render.channels as usize` for `completion_deadline`.
  - Update `PlaybackState` and `fill_frames` to consume `channels` interleaved samples per frame directly from `render.samples` instead of duplicating one mono sample across `channels`.

---

## 6. Architecture & Module Plan

- `src/util.rs`: dotted identifier validation (`is_identifier`), incremental scanner (`scan_identifier`), and deterministic SplitMix64 helpers (`splitmix64`, `hash_unit_bipolar`).
- `src/params.rs`: add `Unit::Milliseconds` (`ms`), `parse_hz`, `SeqKind::Numeric` (`0..z` -> `0..35`, rejecting `.`), and use `scan_identifier` in `TimedParser`.
- `src/expr.rs` & `src/signal_expr.rs`: use `util::scan_identifier` for `&slot` and `~signal` scanning; add internal synthetic node support for block `$pitch`/`$amp` tracks in `eval.rs`.
- `src/signal.rs`: add `LfoShape`, `LfoSync`, `LfoRecipe` with stateless deterministic `rand.step`/`rand.smooth` evaluation.
- `src/score.rs`:
  - Parse bare `NAME:` block definitions (`Statement::Block { line, name, body }`, `BlockLine::Assign` / `BlockLine::Word`) keeping `colon < equals` so non-empty bare colon RHS retains `"bare colon definition"`.
  - Allow optional blank lines and comments between `NAME:` and the first body line; end on subsequent blank line / selection marker / EOF.
  - Add `"lfo"` to `SIGNAL_CONSTRUCTORS`.
  - Accept any valid identifier as `Command.name`.
- `src/dsp/` (new module directory):
  - `src/dsp/mod.rs`: stack graph IR (`DspOp`, `CompiledBlock`), static stack verifier, block-call inliner & cycle detector, voice/unison/bus execution engine and silence-window tail detector.
  - `src/dsp/osc.rs`: PolyBLEP/PolyBLAMP `osc` (`sine`, `tri`, `saw`, `pulse`+PWM, continuous `detune`, thru-zero `fm`, hard `sync` + synced `noise`, 4-tuple PRNG seeding).
  - `src/dsp/filter.rs`: ZDF TPT-SVF `filter` (`lp12`, `lp24`, `hp12`, `bp12`, resonance, continuous saturation, key tracking).
  - `src/dsp/fx.rs`: `distort`, `crush`, `phaser`, `ringmod`, `compress`, `eq`, `pan`, `delay`, `chorus`.
- `src/eval.rs`:
  - `${name}` and `${name=default}` expansion and `scan_identifier` in `expand`.
  - `SignalDecl` resolution for `lfo` and `SignalTrack::Lfo` evaluation (with score-global time reset at `/`).
  - Block registry on `Evaluator`, lazy block compilation at `: BLOCK` invocation, voice `$pitch` & `$amp` synthetic bindings, and updated `Pattern { commands: Vec<CompiledCommand>, logical_duration }` rendered into a stereo score buffer during `finish()` so per-command post-`bus` tails extend naturally into subsequent patterns.
- `src/wav.rs`, `src/playback.rs`: consume interleaved `Render.samples` and fix `frame_count` in `playback.rs`.
- `examples/synth1.ln` & `README.md`:
  - Add `examples/synth1.ln` demonstrating how to build a complete Synth1-style synthesizer in Linenoise (Osc 1 + Sub-osc + Osc 2, FM, Ring Mod / Hard Sync, Filter + Filter ADSR + Saturation + Key Track, Mod Env, LFO modulation, Unison with stereo spread, and post-`bus` effects: distortion, EQ/tone, pan, tempo delay, chorus) and play it across a multi-pattern, multi-voice score.
  - Update `README.md` with documentation for dotted identifiers, `${name=default}`, `ms`, `lfo`, `name:` blocks, `bus`, stereo output, and all built-in DSP words.

---

## 7. Error Handling & Edge Cases

- **Identifiers**: `.a`, `a.`, `a..b`, `a-b` rejected everywhere; `$pitch-12` parses as `($pitch) - 12`; `0: 0123` preserves `"bare colon definition"`.
- **Defaults**: `${}` / `${a=}` / `${unclosed` rejected with line number; unbound `$x` still errors; `${x=1}` does not error when `x` is unbound and does not evaluate `1` when `x` is bound (even if `default` references an undefined variable).
- **Blocks**:
  - Empty block (`foo:\n\n: sine`, `foo:\n`, `foo:\n/`) -> parse error.
  - Block inside open pattern (`: sine\nfoo:\nosc`) -> compile error.
  - Block named after a reserved word (`sine:`, `osc:`, `bus:`, `dup:`) -> parse error.
  - Score/timing builtins (`sr`, `ch`, `bits`, `bpm`, `step`, `scale`, `root`, `mode`, `dur`, `tie`, `degree`) on block-local assignments or sub-block call arguments -> compile error.
  - Multiple `bus` lines in one block -> compile error.
  - Calling a block containing `bus` from another block -> compile error.
  - Direct or mutual recursion between blocks -> compile error with call chain.
  - Stack underflow or final stack depth `!= 1` at `bus` or end of top-level command -> compile error with line number.
  - Using `$pitch`, `$amp`, `&slot`, `~adsr`, `~slide`, or `filter track=` after `bus` -> compile error.
  - Using `$pitch` or `$amp` inside a slide target or scalar parameter -> compile error.
- **DSP domain validation**:
  - Scalar domain violations (`phaser stages` not in `{1, 2, 4, 6}`, `phaser freq.min > freq.max`, `chorus voices` outside `1..=4`, `bus unison` outside `1..=16`, `bus tail < 0`, `delay time` outside `[0.1ms, 10s]`, `delay |spread| > 5s`, `chorus delay` outside `[0.1ms, 50ms]`, `lfo` with both/neither `rate`/`period` or non-positive rate/period or `&`/`~` in arguments) -> compile error.
  - Stability-critical `Mod` violations (`delay feedback` outside `[0.0, 0.99]`, `phaser`/`chorus` `feedback` outside `[-0.95, 0.95]`) -> compile/runtime error.
  - Eager scalar checks + runtime non-finite / division-by-zero checks -> compile error.
  - Output sample outside `[-1.0, 1.0]` -> compile error (atomic WAV / no playback).

---

## 8. Acceptance Criteria

1. **Backwards compatibility & intentional test updates**:
   - `: sine` produces identical PCM audio on all existing examples and `ch=1` tests pass unchanged.
   - Update existing unit tests explicitly affected by the new semantics: `ch=2` tests in `src/eval.rs`, `src/wav.rs`, and `src/playback.rs` for interleaved stereo `samples.len() == 2 * frame_count`; `src/util.rs` for dotted identifiers (`a.b` valid, `.a`/`a.`/`a..b`/`a-b` invalid); `src/score.rs` for `"pad:\n"` (valid empty block header) and `parse_command("sinex")` (deferred to evaluator `"unknown command"`). All other existing unit and CLI integration tests pass unchanged.
2. **Dotted identifiers & defaults**: Tests verify dotted variable/slot/signal/parameter/block names across all expression parsers (`expr`, `params`, `signal_expr`, `eval`), `${name}` and `${name=default}` (lazy evaluation, nested defaults, cycle detection, error cases), and `$pitch-12` subtraction parsing.
3. **LFO signals**: Tests verify all 6 LFO shapes (`sine`, `tri`, `saw`, `square`, `rand.step`, `rand.smooth`), `rate` expressions (with/without `hz`), `period` (`b`/`s`/`ms`), `sync=key` vs `sync=free` (continuity across overlapping voices and patterns, reset at `/`), and deterministic PRNG reproducibility.
4. **Block parsing, stack checking, `$pitch`/`$amp`, and reuse**:
   - Tests verify blank-line delimitation (including blank line after `name:` and comments inside body), `0: 0123` bare-colon rejection, disallowed timing builtins inside blocks, stack operations (`dup`/`drop`/`swap`/`over`/`rot`/`add`/`sub`/`mul`/`mix`/`gain`), static stack error reporting, block-calls-block reuse with local args, cycle detection, lazy validation, and `bus` restrictions.
   - Tests verify `: block degree=&melody transpose=~glide<&t amp=&vel` resolves `$pitch` (with independent tied rests) and `$amp` (`SeqKind::Amp` `0..1` and `.` → `0.0`), and that voice lifetime follows only envelopes referenced in pre-`bus` `gain`.
5. **Oscillators & voice shaping**:
   - `sine`, `tri` (PolyBLAMP), `saw` (PolyBLEP), `pulse` (PolyBLEP + PWM), and deterministic `noise` stay within `[-1.0, 1.0]` (including at low `sr` and extreme `pw`) and produce distinct seeded outputs across oscillators, unison voices, and notes.
   - Continuous `detune` modulation produces no phase jump; `fm` pops stack modulator cleanly (including `fm=0` and `wave=noise`); `mul` produces ring modulation; `sync=1` hard-syncs both pitched waves and repeating synced noise.
   - `filter` (`lp12`, `lp24`, `hp12`, `bp12`) attenuates stopband frequencies, `q` boosts cutoff without `lp24` blowup, `drive` is continuous at `0`, and `track` shifts cutoff with note pitch.
   - `bus unison=4 detune=... spread=1 phase=... transpose=...` produces true stereo (`L != R`), unity at `unison=1 spread=0`, no clipping at `unison > 1`, and clean mono downmix under `ch=1`.
6. **Post-voice stereo effects & tails**:
   - Unit/render tests verify every effect (`distort` `asym`/`soft`/`hard` including continuity at `drive=0`, `crush`, `phaser` 1/2/4/6 stages + quadrature stereo, `ringmod`, `compress`, `eq` + cut-only `tone`, `pan`, `delay` `stereo`/`cross`/`pingpong` + `spread` + `tone`, `chorus` 1–4 voices) produces expected stereo/spectral/temporal behavior and rejects out-of-range feedback/scalar params.
   - A short pluck (`50ms`) into a long delay (`500ms`) verifies that echoes are NOT cut off early by the silence detector, ring into a following pattern, and terminate cleanly after `max(100ms, max_chain_delay)` of silence or at `bus tail=`.
7. **End-to-end Synth1 example (`examples/synth1.ln`)**:
   - `examples/synth1.ln` defines a reusable `synth1:` block exercising dual oscillators, sub-oscillator, FM, ring mod / hard sync, resonant saturating filter + filter ADSR + key track, mod envelope, LFO modulation, unison stereo spread, and post-`bus` effects (`distort`, `eq`, `pan`, `delay`, `chorus`), and uses it in a multi-pattern musical score.
   - Compiles cleanly via `lnc` (tested under both `ch=1` and `ch=2`) and passes strict `[-1.0, 1.0]` validation.
