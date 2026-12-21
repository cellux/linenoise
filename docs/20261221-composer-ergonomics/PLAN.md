# Composer Ergonomics & DSP Upgrade Plan

## Overview

This milestone adds eight complementary language, sequencing, and DSP features to Linenoise, motivated directly by composing full multi-instrument scores across genres (jazz, acid techno, doom metal, cinematic synthscapes, orchestral swells):

1. **Slot visual barlines & double-barline hold** (`|`, whitespace, trailing `||`)
2. **Inline slot sustain / auto-tie** (`-`)
3. **Array / multi-token slots** (`[ ... ]`)
4. **Polyphonic chords** (comma-separated voicings and `Note:quality` named chords)
5. **Additional interpolation curves** (`:in` ease-in and `:s` S-curve)
6. **Built-in musical modes** in `scale=`
7. **Pattern repetition (`repeat N`) & reusable pattern blocks (`%name:` with local overrides)**
8. **DSP & signal ergonomics** (`osc freq=` / `sync.freq=`, `lfo sync=pattern`, `ramp` signal constructor, and `reverb type=fdn|dattorro` with unity wet calibration and `level=`)

All changes preserve Linenoise's core design philosophy: plain-text readability, deterministic rendering, strong parse/evaluation errors with source line numbers, and clean separation between score syntax, evaluation, and DSP.

---

## Feature Specifications

### 1. Slot Visual Barlines & Double-Barline Hold (`|`, whitespace, `||`)

#### Syntax & Semantics
- **Compact single-character slots** (`&name: ...` without outer `[ ... ]`):
  - **Raw `||` detection happens *before* whitespace stripping** so separated single barlines like `&x: | 0 1 | | 2 |` or `&x: 0 1 | |` are never accidentally merged into `||`:
    1. Trim leading and trailing ASCII whitespace (`' '`, `'\t'`).
    2. Inspect raw runs of consecutive `|` characters:
       - Any run of **3 or more consecutive `|`** (e.g. `|||`) anywhere in the slot is a parse error (`"invalid barline '|||' in slot value"`).
       - A raw `||` at the very end of the trimmed string sets `cycling = false` and is stripped; any other raw `||` in the interior or at the start is a parse error (`"'||' is only allowed at the end of a slot value"`).
    3. Iterate the remaining characters, ignoring spaces, tabs, and single `|` characters everywhere (leading, interior, or trailing):
       ```
       &kick:  | 1... | 1... | 1... | 1... |
       &ride:  1..1.1 1..1.1
       &fade:  059f z ||
       &hold:  037ac||
       ```
  - A slot containing no step values after stripping whitespace, single `|`, and trailing `||` (e.g., `&x: ||`, `&x: | |`, `&x:`) is an error (`"slot value is empty"`).
- **Breaking change migration:**
  - Single trailing `|` previously meant non-cycling. Update existing tests in `src/params.rs`, `src/eval/tests.rs`, `tests/cli.rs`, `examples/variables.ln` (line 40: `&vmel: 037ac|` → `&vmel: 037ac||`), and `README.md` to use `||`.

#### Affected Modules
- `src/params.rs`: update `parse_slot_seq` (compact scanner).
- `examples/variables.ln`, `README.md`, unit & CLI tests.

---

### 2. Inline Slot Sustain / Auto-Tie (`-`)

#### Syntax & Semantics
- In both compact slots and array slots (#3), `-` represents **"sustain / hold the previous step"**:
  ```
  &mel: 4-76 --43 | 2--- ....
  &vel: q-rs --op | n--- ....
  ```
- **Value resolution:**
  - At step `i`, `-` resolves to the exact value of step `i - 1` (including chord values when used in chord slots from #4).
  - `-` at **step 0** is an error (`"'-' cannot appear at the start of a slot"`).
  - `-` immediately after a `.` rest (i.e. when step `i - 1` resolved to `None`) is an error (`"'-' cannot follow a rest"`).
  - Chained sustains (`4---`) are valid and each carry forward step 0's value.
- **Voice tie behavior & multi-slot interaction:**
  - `SlotSeq` stores per-step `(value: Option<SlotValue>, sustain: bool)` and exposes `is_sustain(step: usize) -> bool`.
  - During `CommandRecipe::materialize()`, a step `index` computes `auto_tie` as true when **any** slot referenced in the command's `pitch=` or `degree=` expression has `is_sustain(index) == true`.
  - **Rest precedence:** If `self.note_is_rest(index)` is true (e.g., `&a: 0-` combined with `&b: 0.` in `pitch=C4+&a+&b`, or `transpose=&t` resting on step `index`), then:
    - If `explicit_tie` is true, it behaves as a standard explicit tied rest (holding the active voice's pitch/degree).
    - If only `auto_tie` is true (not `explicit_tie`), the rest wins (`tie = false`), so a rest in another slot (`&b` or `transpose=`) cleanly cuts the note instead of turning into a tied rest.
  - **Preceding-rest safety:** If `auto_tie` is true on step `index` (and `explicit_tie` is false), while step `index - 1` was a rest overall (e.g., `pitch=C4+&a+&b` with `&a: 0-` and `&b: .0`, or `transpose=&t` with `&t: .0`), `build_voices` treats step `index` as starting a fresh note (no orphan-tie error) rather than crashing with `"a tied note must follow a note in the same voice"`, whereas an *explicit* `tie=1` after a rest continues to error as before.
  - Effective tie on a non-rest step: `explicit_tie || (auto_tie && !group.is_empty())`, so composers can freely combine `-` for simple sustained notes with explicit `tie=&t` for tied pitch changes (`~sl<`).
  - When `-` appears in `amp`, `transpose`, `dur`, `step`, `tie`, or DSP numeric slots, it repeats the previous step's value **without** triggering `auto_tie`.
  - **Cycling / non-cycling (`||`):**
    - Cycling: wrapping back to step 0 never triggers `-` on step 0 (step 0 is already validated non-sustain).
    - Non-cycling (`||`): holding a final `-` step keeps `is_sustain == true`, so every held step beyond the end of the slot stays tied to the same sustained voice.

#### Affected Modules
- `src/params.rs`: per-step `sustain: bool` flag in `SlotSeq` and `is_sustain(step)`.
- `src/eval/command.rs`: track `explicit_tie` and `auto_tie` on `NoteValues` and apply the rest/preceding-rest rules in `build_voices()`.

---

### 3. Array / Multi-Token Slots (`[ ... ]`)

#### Syntax & Semantics
- Any slot whose trimmed value starts with `[` is parsed as an **array (multi-token) slot**:
  ```
  &bass:  [D2 . . F2 . . A2 . . Ab2 . .]
  &deg:   [0 - - - | -1 - - - | -2 - - - | -4 - - -]
  &funk:  [0 . 0 2 | 3 3.5 4 .]
  &vel:   [0.9 0.5 0.6 0.4 ||]
  &durs:  [1/2b 1/4b 1/4b | 3/4b 1/4b]
  ```
- **Framing & `||` edge cases:**
  - Trimmed value starts with `[`. Locate the first `]`:
    - Missing `]` is an error (`"unclosed '[' in slot value"`).
    - Text inside `[ ... ]` must not contain `[` or `]` (rejects nested/extra brackets like `[0 1] [2 3]` or `[[0]]`).
    - Text after `]` (trimmed of whitespace) must be either empty (`cycling = true`) or exact `||` (`cycling = false`); any other trailing text (including single `|`, `|||`, or extra tokens) is an error.
    - Inside `[ ... ]`, check raw adjacent `|` runs before splitting: `|||` is an error; `||` is allowed **only** as the final token inside `[ ... ]` (with optional whitespace before `]`, so both `[0 1 ||]` and `[0 1||]` are accepted, where `[0 1||]` strips the trailing `||` from the final token), provided `||` was **not** also placed after `]` (reject `[0 1 ||]||` as duplicate `||`). Any interior `||` is an error.
  - Whitespace (`' '`, `'\t'`) separates tokens inside `[ ... ]`.
  - Standalone `|` tokens are ignored visual barlines.
  - Empty array (`[]`, `[ | ]`, `[ || ]`) is an error (`"slot value is empty"`).
  - Multi-line array slots work automatically via existing `\` line continuations.
- **Token grammar per `SeqKind` (plain literals only—no compound arithmetic or slot refs):**
  - **`.`**: rest (`None`) for `Pitch`, `Degree`, `Transpose`; `0.0` for `Amp`; error for `Duration` and `Numeric`.
  - **`-`**: sustain/repeat previous step (error at step 0 or after a rest), identical to #2.
  - **`Pitch`**:
    - Note literal (`D2`, `Ab2`, `F#4`, `C-4`) → MIDI note number.
    - Signed or unsigned decimal number (`-2`, `+7`, `0`, `12`, `0.5`) → semitone value.
    - Named chord (`C3:m9`) or comma-separated chord (`C3,Eb3,G3`, `C2,C3:m9`) → `SlotValue::Chord(Vec<f64>)` (see #4).
  - **`Degree`**:
    - Signed or unsigned decimal number (`-1`, `0`, `3.5`, `11`) → scale degree.
    - Comma-separated chord degrees (`0,2,4,8`, `-1,1,3,7`) → `SlotValue::Chord(Vec<f64>)` (see #4).
  - **`Transpose`**:
    - Signed or unsigned decimal number (`-1`, `0`, `+1`, `0.5`) → semitone offset.
  - **`Amp`**:
    - Non-negative finite decimal number (`0`, `0.35`, `1`, `1.2`) → direct linear amplitude (NOT divided by 35). Negative numbers are rejected.
  - **`Duration`**:
    - **Plain duration literal** (strict literal subset—no `+`, `-`, `*`, parentheses, or `&slot`):
      - `<unsigned-number><unit>` (`2b`, `0.5b`, `250ms`, `1.5s`), OR
      - `<unsigned-number>/<unsigned-number><unit>` (`1/2b`, `3/16b`, `5/2ms`, denominator `> 0`)
      → stored as typed `SlotValue::Dur(f64, DurUnit)` (where `DurUnit` is `Beats` or `Seconds`, evaluated to seconds using the command's `bpm` so `TimedValue::Dur` is returned to `eval_timed` / DSP duration mods), OR
    - **Plain unsigned/signed decimal number** (`0`, `1`, `0.5`, `2`) → `SlotValue::Scalar(f64)` (`TimedValue::Num`, usable in scaled expressions like `dur=&d*1b`).
    - Negative durations (e.g. `-1/2b`), unitless fractions (`1/2`), and compound expressions (`1/2b+1/4b`) are rejected as invalid duration tokens.
  - **`Numeric`** (DSP parameters and `tie=`):
    - Signed or unsigned finite decimal number (`-6`, `0`, `1200`, `0.75`).
- **`tie=` and DSP duration mods (`delay time=`, `comb time=`, `reverb decay=`, `haas time=`):**
  - Switch `tie_map` in `src/eval/evaluator.rs` from `SeqKind::Duration` to **`SeqKind::Numeric`** (which already rejects `.` and accepts base-36 digits in compact slots and plain numbers in array slots, while cleanly rejecting duration tokens like `[1/2b]` in `tie=`).
  - Update `eval_timed` in `src/params.rs` so its slot-resolver callback returns `Option<TimedValue>` (preserving `TimedValue::Dur` for typed duration array slots and `TimedValue::Num` for scalar slots).
  - Update `BlockCompiler::mod_duration` (`src/eval/compile.rs`) and `CommandRecipe::dsp_duration_slots` (or `SeqKind::Duration` in `mod_kinds`) so duration array slots like `&d: [1/8b 1/4b 250ms]` work seamlessly in modulated DSP duration parameters (`delay time=&d`, `comb time=&d`, `reverb decay=&d`, `haas time=&d`), resolving beat-unit steps via the command's `bpm` into seconds!

#### Affected Modules
- `src/params.rs`: `SlotValue` enum (`Scalar(f64)`, `Dur(f64, DurUnit)`, `Chord(Vec<f64>)`), array slot parser, `eval_timed` returning `Option<TimedValue>` from slot resolver.
- `src/eval/evaluator.rs`: switch `tie_map` to `SeqKind::Numeric`; collect `dsp_duration_slots` (or generalize `dsp_slot_map`) for `SeqKind::Duration`.
- `src/eval/compile.rs` & `src/eval/command.rs`: wire `SeqKind::Duration` into `mod_duration` and `build_track` so `SlotValue::Dur` converts to seconds with `self.bpm`.

---

### 4. Polyphonic Chords (Comma-Separated Voicings & `Note:quality` Named Chords)

#### Syntax & Semantics
- **Comma-separated voicings** (no internal whitespace) work in both `pitch=` and `degree=`, either inline or as tokens inside `[ ... ]` array slots:
  ```
  : noir_pad pitch=C3,G3,D4,Eb4 step=4b dur=4b amp=0.13 >>@lexicon
  : noir_pad root=C3 degree=0,2,4,8 step=4b dur=4b amp=0.13 >>@lexicon

  &prog: [C3,Eb3,G3,D4 - - - | Bb2,D3,F3,C4 - - - | Ab2,Eb3,G3,C4 - - -]
  : noir_pad pitch=&prog dur=1b amp=0.12 >>@lexicon
  ```
- **Named chord symbols (`Note:quality`)** work in `pitch=` (inline and inside `[ ... ]` pitch slots), and compose freely with commas (e.g. `C2,C3:m9` flattens into `[C2, C3, Eb3, G3, Bb3, D4]`):
  - Syntax: `<note-literal>:<quality>` where `<note-literal>` has an explicit octave (`C3`, `Ab2`, `C#2`, `F#4`).
  - Quality matching is **case-sensitive** so `M` / `M7` / `M9` (major) remain distinct from `m` / `m7` / `m9` (minor).
  - Supported chord qualities (semitone offsets from root):
    - Triads & power: `5` (`[0,7]`), `maj` / `M` (`[0,4,7]`), `m` / `min` (`[0,3,7]`), `dim` (`[0,3,6]`), `aug` (`[0,4,8]`), `sus2` (`[0,2,7]`), `sus4` (`[0,5,7]`)
    - Sixths & add: `6` (`[0,4,7,9]`), `m6` (`[0,3,7,9]`), `add9` (`[0,4,7,14]`), `madd9` (`[0,3,7,14]`)
    - Sevenths: `7` (`[0,4,7,10]`), `maj7` / `M7` (`[0,4,7,11]`), `m7` (`[0,3,7,10]`), `mM7` / `mmaj7` (`[0,3,7,11]`), `dim7` (`[0,3,6,9]`), `m7b5` / `hdim7` (`[0,3,6,10]`), `7sus4` (`[0,5,7,10]`)
    - Extended & altered: `9` (`[0,4,7,10,14]`), `maj9` / `M9` (`[0,4,7,11,14]`), `m9` (`[0,3,7,10,14]`), `7b9` (`[0,4,7,10,13]`), `7#9` (`[0,4,7,10,15]`), `7b13` (`[0,4,7,10,20]`), `11` (`[0,4,7,10,14,17]`), `m11` (`[0,3,7,10,14,17]`), `maj7#11` (`[0,4,7,11,18]`), `13` (`[0,4,7,10,14,21]`)
  - Unknown chord quality returns a clear error (`"unknown chord quality 'foo'"`).
  - Named chord symbols in `degree=` or non-pitch slots are rejected with a clear error.
- **Inline grammar & precedence (comma binds tighter than arithmetic and slides):**
  - In `signal_expr.rs`, introduce a dedicated `allow_chords: bool` mode flag **separate from `allow_notes: bool`**:
    - Top-level command `pitch=` parses with `allow_notes = true, allow_chords = true`.
    - Top-level command `degree=` parses with `allow_notes = false, allow_chords = true`.
    - Monophonic DSP parameters (`osc pitch=`, `osc sync.pitch=`, `comb pitch=`) parse with `allow_notes = true, allow_chords = false` so chords are **rejected** in monophonic DSP contexts.
    - All other parameters (`amp`, `transpose`, `dur`, `step`, `tie`, other DSP mods) parse with `allow_notes = false, allow_chords = false`.
  - When `allow_chords == true`, a **chord atom** is parsed at the primary/atom level (tighter than unary/binary `+`, `-`, `*`, `/` and tighter than `~slide<` / `~slide>`):
    - In `pitch` mode, a chord element is a note literal (`C3`), a named chord (`C3:m9`), or an optionally signed number (`-2`, `60`). Two or more elements separated by `,` form a `RawSignalExpr::Chord(Vec<f64>)` (and a standalone `C3:m9` also forms `RawSignalExpr::Chord(Vec<f64>)`).
    - In `degree` mode, a chord element is an optionally signed number (`-1`, `0`, `2.5`, `8`). Two or more elements separated by `,` form `RawSignalExpr::Chord(Vec<f64>)`.
    - Thus:
      - `pitch=C3,E3,G3+12` parses as `Chord([C3, E3, G3]) + 12` (transposes the whole chord up an octave).
      - `pitch=C3,E3,G3+~vib*0.2` adds vibrato to every voice in the chord.
      - `pitch=~sl<C3,E3,G3` and `pitch=~sl<&chords>` glide every voice in the chord.
      - `degree=-1,1,3,7` parses as `Chord([-1.0, 1.0, 3.0, 7.0])`.
    - Leading comma (`,C3`), trailing comma (`C3,`), and empty elements (`C3,,E3`) are parse errors.
    - Note: unary `-` followed by a number followed by `,` (e.g. `-1,1,3,7`) must be handled at the atom/unary boundary in `allow_chords` mode so `-1` is the first element of the chord rather than `-(1,1,3,7)`.
- **Broadcasting & arity rules:**
  - At step `index`, the `pitch=` or `degree=` expression yields either `None` (rest) or a `Vec<f64>` of `K >= 1` values (a single note is `K = 1`).
  - **Single chord source per expression:** Checked per expression at preparation/materialization time:
    - An expression may contain **at most one** polyphonic source (either one inline `Chord` literal, or references to at most one chord-valued slot—i.e., a slot where any step has arity > 1).
    - Combining two distinct chord-valued slots (`&c1+&c2`), or combining an inline chord with a chord-valued slot (`C3:m+&c1`), is rejected (`"cannot combine multiple chord sources in one expression"`).
    - Referencing the *same* chord slot twice in one expression (e.g. `&c1*2` or `&c1+&c1`) broadcasts lane-by-lane (`lane j` with `lane j`) cleanly.
  - Mixed single-note and chord steps in one untied slot (e.g. `[E2 E2,B2]`) are fully supported: step 0 spawns 1 voice, step 1 spawns 2 voices.
- **Ties, tied rests, & `-` on chords:**
  - Each step group with chord arity `K` spawns `K` independent `Voice` instances sharing the command's post-`bus`, with sequential `voice_index` values so free-phase oscillators and noise seeds decorrelate across chord voices.
  - `-` (sustain) carries all `K` notes forward as tied voices.
  - **Tied rest on a chord:** Just like single notes in existing Linenoise (`tie=1` on a `.` rest holds the preceding pitch/degree), `[C3,E3,G3 .]` with `tie=01` holds all `K = 3` lanes of the preceding chord rather than failing an arity check.
  - **Explicit `tie=1` between two non-rest chords:** Ties lane `j` to lane `j` (enabling polyphonic chord glides when combined with `~sl<` / `~sl>`). If two non-rest steps in the same tied group have different arities (`K_prev != K_next`), return an error (`"cannot tie chords with different note counts"`).

#### Affected Modules
- `src/chord.rs` (new module, re-exported/wired from `src/lib.rs`): chord quality lookup table and `try_parse_chord_literal`.
- `src/params.rs`, `src/signal_expr.rs`: `allow_chords` flag, chord atom parsing, `RawSignalExpr::Chord(Vec<f64>)` / `ResolvedSignal::Chord(Vec<f64>)`, chord slot parsing in `[ ... ]`.
- `src/eval/command.rs`: generalize `build_voices` / `build_voice` to expand each tied note group across chord lanes `0..K`, validate single-chord-source and tie-arity rules, and handle tied rests on chords.

---

### 5. Additional Curve Shapes (`:in` and `:s`)

#### Syntax & Semantics
- Extend `Curve` in `src/signal.rs` with two new curve modifiers usable everywhere curves are accepted (`env` / `adsr` `attack`, `decay`, `release`; `slide` `dur`; `ramp` `dur`):
  - **`:in`** — endpoint-safe exponential ease-in (slow start, fast finish), exact mirror of `:exp`:
    - Formula: `1.0 - Curve::Exp.eval(1.0 - t)` = `(e^(5t) - 1) / (e^5 - 1)`
    - Exact endpoints: `eval(0.0) == 0.0`, `eval(1.0) == 1.0`.
  - **`:s`** — smooth cosine S-curve (ease-in-out: slow start, fast middle, slow finish):
    - Formula: `0.5 * (1.0 - (PI * t).cos())`
    - Exact endpoints: `eval(0.0) == 0.0`, `eval(1.0) == 1.0`, `eval(0.5) == 0.5`.
- Existing `:lin` and `:exp` are completely unchanged.

#### Affected Modules
- `src/signal.rs`: add `Curve::In` and `Curve::S` to `Curve::parse` and `Curve::eval`, plus unit tests verifying endpoints, monotonicity, symmetry (`In(t) + Exp(1 - t) ≈ 1`), and `S(0.5) == 0.5`.

---

### 6. Built-in Musical Modes in `scale=`

#### Syntax & Semantics
- Add the standard diatonic church modes plus Phrygian Dominant to `named_offsets` in `src/scale.rs`:
  | Canonical Name | Alias | Semitone Offsets |
  |---|---|---|
  | `ionian` | *(alias of `major`)* | `[0, 2, 4, 5, 7, 9, 11]` |
  | `dorian` | `dor` | `[0, 2, 3, 5, 7, 9, 10]` |
  | `phrygian` | `phr` | `[0, 1, 3, 5, 7, 8, 10]` |
  | `lydian` | `lyd` | `[0, 2, 4, 6, 7, 9, 11]` |
  | `mixolydian` | `mix` | `[0, 2, 4, 5, 7, 9, 10]` |
  | `aeolian` | *(alias of `minor`)* | `[0, 2, 3, 5, 7, 8, 10]` |
  | `locrian` | `loc` | `[0, 1, 3, 5, 6, 8, 10]` |
  | `phrygian-dominant` | `pd` | `[0, 1, 4, 5, 7, 8, 10]` |
- None of these names or aliases collide with valid compact custom offset strings (which only accept `0–9` and `a–b`).

#### Affected Modules
- `src/scale.rs`: extend `named_offsets` and add unit tests.

---

### 7. Pattern Repetition (`repeat N`) & Reusable Pattern Blocks (`%name:`)

#### Syntax & Semantics
1. **`repeat N` directive:**
   - Syntax: `repeat <N>` as the **final statement of an open pattern** (before the blank line, selection marker `/` or `.`, or EOF).
   - Parser tokenization in `src/score.rs`: match only when the first whitespace-delimited token is exact `"repeat"` (so a variable assignment `repeat=4` continues to parse as `Statement::Settings`). Bare `repeat` with no argument or extra trailing tokens is a parse error.
   - `<N>` is evaluated as an expression in the current `ScopeEnv` (e.g. `repeat 2`, `repeat $bars`) and must be an exact finite integer in `1..=10_000` (preventing accidental OOM on huge integers; `<= 0`, fractional, or `> 10_000` are errors).
   - Semantics in `commit_pattern()`:
     - Because `Pattern`, `Voice`, `CommandMeta`, and `SignalTrack` are not `Clone`, fill `commands` once against `pattern_logical`, then loop `0..repeat_count` calling `build_voices` + `build_post_bus_tracks` to construct and push `N` independent sequential `Pattern` instances.
     - Each repetition advances `score_start` by `pattern_logical`, so `sync=free` LFOs/ramps advance continuously across repeats while `sync=pattern` LFOs/ramps reset at the start of each repeat, and tails from repeat `k` overlap repeat `k + 1`.
   - Validation:
     - `repeat` when no pattern is open is an error (`"repeat must follow a pattern"`).
     - Any statement (`Command`, `PatternCall`, or a second `Repeat`) while `pending_repeat` is already set—without a separating blank line—is an error (`"repeat must be the last line of a pattern"`).
     - `repeat` inside a `%name:` definition body is a parse error (`"repeat is not allowed inside a pattern block"`).
2. **Reusable pattern blocks (`%name:`):**
   - **Definition:**
     ```
     %drums:
     : kick_909 pitch=A1+&k.1 dur=1/2b amp=0.5 >>@kick
     : hat_cl   pitch=C4+&ch.1 dur=1/4b amp=&ch.v*0.14 >>@master
     ```
     - Header is `%<ident>:` with no trailing tokens (validated with `is_identifier`).
     - Unlike `parse_block` / `parse_bus`, **`parse_pattern_block` must NOT skip leading blank lines after `%name:`** (so `%empty:\n\n: osc` immediately terminates with an empty-body error instead of swallowing `: osc`).
     - Body collects `: ...` commands (including nested `: %other` invocations) and ignores comment-only lines, terminating on the first blank line, selection marker, or EOF.
     - Empty body or non-command lines (settings, slots, signals, `repeat`) inside `%name:` are parse errors.
     - Defining `%name:` while a pattern is open (without a preceding blank line) is an error, matching `inst:` and `@bus:`, and sets `self.seen_music = true`.
     - Redefining `%name:` overwrites the previous definition for subsequent invocations (matching `inst:` blocks).
     - Defining `%name:` does **not** emit audio on its own.
   - **Invocation (`: %name [k=v ...]`):**
     ```
     : %drums
     : %chorus root=D3 cut=600
     ```
     - Inside a pattern, `: %name [k=v ...]` expands every command in `%name`'s body into the current open pattern (setting `self.pattern_open = true`, `self.seen_music = true`).
     - **Scope & override precedence:**
       - `prepare_command` accepts an optional inherited `base_scope: Option<Rc<LocalFrame>>`.
       - `: %name k=v ...` builds an enclosing `LocalFrame` (chained onto any outer `base_scope` for nested `: %other` calls) containing the override bindings, so inner commands inherit those values unless the inner command explicitly specifies its own override (e.g., an inner command's `root=C3` shadows the caller's `root=D3`, while omitted params and `$root`/`${root=C3}` inherit `D3`).
       - Allowed override keys: scoped settings (`bpm`, `step`, `dur`, `root`, `scale`, `amp`, `transpose`) and arbitrary user variables.
       - **Rejected on `: %name`:**
         - Duplicate parameter keys (`"duplicate parameter 'root'"`).
         - `GlobalOnly` settings (`sr`, `ch`, `bits`).
         - `LocalOnly` note-identity parameters (`pitch`, `degree`, `tie`), which would ambiguously conflict with inner commands (e.g. a caller's `pitch=` colliding with an inner command's `degree=`).
         - Command prefixes (`:A_ %name`), piped stages (`: %name | ...`), and bus routing suffixes (`>>@bus`, `>@bus`).
     - Calling an undefined `%name` is an error (`"undefined pattern block '%name'"`).
     - Recursive / cyclic pattern block calls (`%a` → `%b` → `%a`) are detected via a call-stack `Vec<String>` / `HashSet<String>` and rejected (`"cyclic pattern block reference '%a'"`).
     - Multiple `: %name` calls and regular `: ...` commands can be freely mixed in the same pattern, and followed by `repeat N`.

#### Affected Modules
- `src/score.rs`: add `PatternBlock`, `Statement::PatternBlock(PatternBlock)`, `Statement::PatternCall { line, name, params }`, `Statement::Repeat { line, count }`; ensure `"repeat"` token check does not break `repeat=4`, and `%name:` does not skip leading blank lines.
- `src/eval/evaluator.rs`: store `pattern_blocks: HashMap<String, PatternBlock>`, thread `base_scope: Option<Rc<LocalFrame>>` into `prepare_command`, implement recursive expansion with cycle guard and override validation, and loop `0..repeat_count` in `commit_pattern()`.

---

### 8. DSP & Signal Ergonomics

#### 8a. `osc freq=` and `sync.freq=`
- Add `freq` and `sync.freq` to `osc`'s allowed parameters in `src/dsp/osc.rs`:
  - Both take **unitless Hz expressions** parsed via `ctx.mod_signal(value, line, false)`, matching every existing DSP `freq=` parameter (`filter`, `comb`, `eq`, `ringmod`).
  - `freq` and `pitch` are **mutually exclusive** on the same `osc` node (`"osc cannot specify both 'pitch' and 'freq'"`).
  - `sync.freq` and `sync.pitch` are **mutually exclusive** on the same `osc` node (`"osc cannot specify both 'sync.pitch' and 'sync.freq'"`).
  - When `freq` is provided, `osc` uses `freq.max(0.0)` directly in Hz (bypassing `midi_to_freq` and default `$pitch`); `detune` still applies symmetrically in semitones (`2^(detune / 24)`), and `pw`, `fm`, `sync`, `phase`, `amp` behave identically.
  - Because `freq` does not require a voice pitch, `osc freq=440` works both pre-bus and post-bus (update the post-bus error strings in `src/eval/compile.rs` and `src/dsp/osc.rs` to mention `freq` / `sync.freq`).
- **Inline command hoisting (`src/score.rs` `parse_inline_first_stage`):**
  - Currently `parse_inline_first_stage` hoists builtin params (like `pitch` and `degree`) from the first inline stage into `command_params`, which would silently swallow `pitch=C4` on `: osc pitch=C4 freq=440`.
  - Fix: when the first inline stage is `osc` and contains `freq=`, reject if the same stage also contains `pitch=` or `degree=` (`"osc cannot specify both 'pitch' and 'freq'"` / `"osc cannot specify both 'degree' and 'freq'"`), so inline `: osc wave=sine freq=195` works cleanly while conflicting combinations always error.

#### 8b. `lfo sync=pattern` and `ramp` Signal Constructor
- **`LfoSync::Pattern`:**
  - Extend `LfoSync` in `src/signal.rs` with `Pattern` (`sync=pattern`).
  - Pass `pattern_seconds = sample as f64 / sr` explicitly into `SignalTrack::eval` (alongside `elapsed` and `score_seconds`).
  - In pre-bus voices and command post-buses, `pattern_seconds` starts at `0.0` at the beginning of each pattern (and resets on each `repeat N` iteration).
  - In score-level `@bus:` strips (`score_start == 0`), `pattern_seconds == score_seconds` (matching how `sync=key` already behaves in `@bus:`).
- **`ramp` signal constructor:**
  - Add `"ramp"` to `SIGNAL_CONSTRUCTORS` in `src/score.rs` (`~name: ramp ...`).
  - Add `RampRecipe { dur: f64, curve: Curve, from: f64, to: f64, sync: LfoSync }` in `src/signal.rs`, `ResolvedSignal::Ramp(RampRecipe)` and `SignalTrack::Ramp(RampRecipe)` in `src/eval/signal.rs`.
  - Parameters:
    - `dur=<duration>[:<curve>]` (required; unified duration grammar + optional `:lin`/`:exp`/`:in`/`:s`, default `:lin`; must resolve to finite `> 0.0` seconds).
    - `from=<scalar>` (optional, default `0.0`; must be finite).
    - `to=<scalar>` (optional, default `1.0`; must be finite).
    - `sync=key|pattern|free` (optional, default `pattern`).
    - Reject duplicate parameters and unknown parameter names (matching `parse_lfo` / `parse_env`).
  - Evaluation:
    - `t` is selected by `sync` (`elapsed`, `pattern_seconds`, or `score_seconds`).
    - `value(t) = from + (to - from) * curve.eval((t / dur).clamp(0.0, 1.0))`.
    - For `t <= 0`, returns `from`; for `t >= dur`, holds `to`.
  - **Wiring checklist:**
    - Wire `ResolvedSignal::Ramp` in **both** per-voice `build_track` AND `build_post_bus_track` (`src/eval/signal.rs`) so `ramp` works in post-bus and `@bus:` strips (and is never silently zeroed by a wildcard fallback).
    - Add `"ramp"` rejection arm in `resolve_slide` (`src/eval/evaluator.rs`, e.g., `"cannot use ramp '~name' as a slide"`).
    - Voice lifetime: `ramp` is a control modulator (like `lfo`), **not** a lifetime-extending envelope, because it holds `to` indefinitely after `dur`.

#### 8c. `reverb type=fdn|dattorro`, Unity Wet Gain Calibration, and `level=`
- Extend `reverb` in `src/dsp/reverb.rs`:
  - **New parameters:**
    - `type=fdn|dattorro` (static enum string, default `fdn`; unknown values are compile errors).
    - `level=<mod>` (modulatable output gain multiplier, default `1.0`, clamped `>= 0.0`).
  - **Existing parameters preserved for both topologies:** `decay`, `size` (`[0.25, 2.0]`), `predelay` (`[0s, 0.5s]`), `damp` (`[0, 1]`), `mod` (`[0, 1]`), `width` (`[0, 1]`), `mix` (`[0, 1]`).
  - **FDN (`type=fdn`) unity wet calibration:**
    - Keep the 8-line Hadamard FDN tank math and stability completely unchanged.
    - Calibrate the post-tank wet output tap scale so stereo pink noise at `decay=2s, size=1, damp=0.5, mod=0.2, width=1, mix=1, level=1` yields wet RMS within **`±1.5 dB`** (`[0.84, 1.19]` linear ratio) of dry input RMS, while keeping outputs bounded and stable across the entire parameter range.
  - **Dattorro (`type=dattorro`) plate/hall topology:**
    - Implement Jon Dattorro's 1997 figure-eight reverberator:
      1. Shared stereo pre-delay (`predelay`).
      2. Mono sum input → bandwidth 1-pole LP (gentle HF pre-damping linked to `damp`) → 4 cascaded input allpass diffusers (delay lengths scaled from Dattorro's 29,761 Hz reference `[142, 107, 379, 277]` to `sr` and clamped to `>= 1.0`, diffusion gains `[0.75, 0.75, 0.625, 0.625]`).
      3. Cross-coupled stereo figure-eight tank (two halves `A` and `B`), each containing:
         - Modulated decay allpass #1 (reference `[672, 908]`, gain `0.70`, excursion scaled by `mod` and clamped to `<= 0.45 * (base - 1.0).max(0.0)` for safety even at `sr=8`)
         - Tank delay #1 (reference `[4453, 4217]`)
         - 1-pole damping LP (controlled by `damp`)
         - Decay allpass #2 (reference `[1800, 2656]`, gain `0.50`)
         - Tank delay #2 (reference `[3720, 3163]`)
         - All tank lengths scaled by `(sr / 29761.0) * size` and clamped to `>= 1.0`.
         - **Per-half-loop decay gain:** Because decay gain `g` is applied once per half-loop (twice per full `A → B → A` round-trip), compute `g` from each half-loop's scaled duration `T_half = (ap1 + d1 + ap2 + d2) / sr` (`g = 10^(-3 * T_half / decay)`, clamped to `[0.0, 0.9995]`), so `decay` (RT60 in seconds) matches `type=fdn` accurately rather than decaying twice as fast!
      4. Classic Dattorro 7-tap stereo output summation for left and right channels (all tap offsets scaled by `(sr / 29761.0) * size` and clamped to `[1.0, line_len]` so extreme low `sr` like `sr=8` never panics or indexes out of bounds), M/S stereo `width` control, unity wet gain calibration within `±1.5 dB` of dry pink-noise RMS matching `type=fdn`, dry/wet `mix`, and final `level` gain.
  - **Tail quiet window (`tail_delay_samples`):**
    - For `type=fdn`: unchanged (predelay + diffusion + longest tank line).
    - For `type=dattorro`: predelay + sum of input diffusion lengths + longest half-loop sum (`ap1 + d1 + ap2 + d2`), so `quiet_window_samples` never truncates sparse tails prematurely.
  - **Audit of existing tests and examples:**
    - Audit existing unit/CLI tests that pass `amp=0.5..1.0` into `reverb mix=1` (`src/eval/tests.rs:2284,2301,2310,2767`, `tests/cli.rs:925`) and adjust test input amps if unity wet gain pushes any sample above `[-1.0, 1.0]`.
    - Render and verify **all** reverb-using examples (`examples/space.ln`, `examples/inline.ln`, `examples/church_organ.ln`, `examples/celtic_flute.ln`, `examples/goa_trance.ln`, `examples/blade_runner.ln`, `examples/deep_note.ln`, `examples/midnight_jazz.ln`, `examples/tresor_acid.ln`, `examples/nordic_doom.ln`) and tune `@bus:` makeup gains where needed so none clip above `[-1.0, 1.0]`.

---

## Architecture & Implementation Boundaries

| Area | Primary Files | Key Changes |
|---|---|---|
| Curves & Signals | `src/signal.rs`, `src/eval/signal.rs`, `src/eval/program.rs`, `src/eval/evaluator.rs` | `Curve::In`, `Curve::S`, `LfoSync::Pattern`, `RampRecipe`, `SignalTrack::Ramp`, thread `pattern_seconds` into `SignalTrack::eval`, `build_post_bus_track` `Ramp` arm, `resolve_slide` `ramp` guard |
| Scales & Chords | `src/scale.rs`, `src/chord.rs` | Diatonic modes + `phrygian-dominant`; `Note:quality` chord interval table & parser |
| Slots & Params | `src/params.rs`, `src/expr.rs`, `src/signal_expr.rs` | Raw `||` check + barline `|` & whitespace stripping, `-` sustain, `[ ... ]` array slots, `SlotValue` (`Scalar`/`Dur`/`Chord`), `allow_chords` flag & tight `,` chord grammar, `eval_timed` `Option<TimedValue>` resolver |
| Score Parser | `src/score.rs` | `PatternBlock` (`%name:`, no leading-blank skip), `PatternCall` (`: %name [k=v ...]`), `Repeat` (token-delimited `repeat N`), `"ramp"` constructor, inline `osc freq=` conflict check |
| Evaluator & Voices | `src/eval/evaluator.rs`, `src/eval/command.rs`, `src/eval/compile.rs` | Pattern block storage/expansion/parent `LocalFrame` overrides/cycle guard, `repeat N` rebuild loop, `tie_map` → `SeqKind::Numeric`, `mod_duration` → `SeqKind::Duration`, auto-tie `-` rest handling, polyphonic chord voice expansion & tie-arity/tied-rest rules |
| DSP Blocks | `src/dsp/osc.rs`, `src/dsp/reverb.rs` | `osc freq=` / `sync.freq=` (unitless Hz); `reverb type=fdn|dattorro`, per-half-loop RT60, `sr=8` clamping, unity wet calibration, `level=` |
| Docs & Examples | `README.md`, `examples/*.ln` | Document new features; migrate `&vmel: 037ac||` in `examples/variables.ln`; audit & tune reverb bus gains across all reverb-using examples |

---

## Edge Cases & Error Handling

1. **Slot barlines & `||`:**
   - `&x: 0|1|2`, `&x: | 0 1 2 |`, `&x: | 0 1 | | 2 |` all cycle cleanly (separated single pipes never collapse into `||`).
   - `&x: 0 1 2 ||` holds `2` (non-cycling).
   - `&x: 0||1` → error (`'||'` only at end); `&x: 01|||` → error (invalid `|||`); `&x: ||` or `&x: | |` → error (empty).
2. **Sustain `-`:**
   - `&x: -01` → error (step 0). `&x: 0.-` → error (follows rest). `&x: 0-` in `dur=` or `amp=` → holds step 0 value without creating a voice tie.
   - `&m: 0-` in `pitch=` or `degree=` → ties step 1 to step 0 without explicit `tie=`.
   - `&m: 0-||` → non-cycling final `-` continues sustaining across pattern fill.
   - Multi-slot rest precedence: `&a: 0-` + `&b: 0.` in `pitch=C4+&a+&b` rests on step 1; `&a: 0-` + `&b: .0` starts a fresh note on step 1 instead of erroring on an orphan auto-tie (explicit `tie=1` after a rest still errors).
3. **Array slots `[ ... ]`:**
   - Unclosed `[0 1` → error; nested/extra `[[0]]` or `[0 1] [2 3]` → error; stray `[0 1] foo` → error; duplicate `[0 1 ||]||` → error; empty `[]` → error.
   - `[0 1 ||]`, `[0 1||]`, `[0 1]||`, `[0 1] ||` all mark non-cycling cleanly.
   - Negative amplitude `[-0.5]` in `Amp` → error; `.` in `Duration`/`Numeric` → error; compound `[1/2b+1/4b]` or negative `[-1/2b]` in `Duration` → error; duration tokens `[1/2b]` in `tie=` → error (`SeqKind::Numeric`).
   - Duration tokens `[1/2b 250ms]` work in `dur=`, `step=`, and DSP duration mods (`delay time=`, `comb time=`, `reverb decay=`, `haas time=`), resolving beat units with the command's `bpm`.
4. **Chords:**
   - `C3:unknown` → error; `C:m9` (missing octave) → error; `C3,`, `,C3`, `C3,,E3` → error; chords in monophonic DSP (`osc pitch=C3:m9`, `comb pitch=C3,E3`) or `amp=`/`dur=`/`transpose=` → error.
   - `pitch=C3,E3,G3+12` transposes all 3 voices; `pitch=~sl<C3,E3,G3` glides all 3 voices; `degree=-1,1,3,7` parses cleanly.
   - Two distinct chord sources (`&c1+&c2` or `C3:m+&c1`) → error; repeating one chord slot (`&c1+&c1`) broadcasts lane-by-lane.
   - Mixed untied single + chord steps (`[E2 E2,B2]`) spawn 1 then 2 voices.
   - Tied rest on chord (`[C3,E3,G3 .]` with `tie=01`) holds all 3 lanes; tying mismatched non-rest arities (`[C3,E3,G3 C3,E3,G3,B3]` with `tie=01`) → error.
5. **Pattern blocks & `repeat N`:**
   - `repeat=4` continues to parse as a variable assignment; bare `repeat`, `repeat 0`, `repeat 1.5`, `repeat 10001`, `repeat` with no open pattern, duplicate `repeat`, or command after `repeat` without blank line → error.
   - `%name:` followed immediately by blank line (`%empty:\n\n: osc`) → empty-body error; non-command line or `repeat` inside `%name:`, or `%name:` inside an open pattern → error.
   - `: %missing`, cyclic `: %a`, `:A_ %name`, `: %name | ...`, `: %name >>@bus`, duplicate override keys, `sr`/`ch`/`bits`, or `pitch`/`degree`/`tie` on `: %name` → error.
   - Selection markers `/` and `.` commit all `N` repeats before switching selection state.
6. **`osc freq=` & `ramp` & `reverb`:**
   - `osc pitch=C4 freq=440`, `: osc pitch=C4 freq=440`, `: osc degree=&m freq=440`, `osc sync.pitch=C4 sync.freq=440` → error.
   - `ramp` missing `dur`, `dur <= 0`, duplicate params, non-finite `from`/`to`, unknown `sync`, or used as a slide (`~r<`) → error.
   - `reverb type=invalid` → error; `reverb type=dattorro` at `sr=8` and `sr=48000` across `size=0.25..2.0`, `decay=0.05s..30s`, `mod=0..1` stays finite, bounded, and never panics.

---

## Acceptance Criteria

1. **Unit & integration test coverage** for every feature and edge case:
   - `params.rs` tests: barlines, whitespace, raw `||` vs `| |`, `|||` error, `-` sustain, `[ ... ]` parsing for all 6 `SeqKind`s (including duration literals and `||` framing variants), chord tokens, and all error paths.
   - `scale.rs` & `chord.rs` tests: all 8 new mode names/aliases, all 28 named chord qualities (including case-sensitive `M7` vs `m7`), invalid quality errors.
   - `signal.rs` & `eval/tests.rs` tests: `:in` and `:s` curves, `LfoSync::Pattern` resetting across patterns and repeats, `ramp` across `key`/`pattern`/`free` and in post-bus/`@bus:` strips, auto-tie `-` (including multi-slot rest precedence), duration array slots in `step=`/`dur=`/`delay time=`, polyphonic chord voice generation/broadcasting/comma precedence/gliding/tied-rests/arity-error/DSP rejection, `%name:` expansion/nesting/parent-scope overrides/cycle-detection/empty-body error, `repeat N` timing/tail overlap/error cases.
   - `dsp/osc.rs` & `eval/tests.rs` tests: `freq=` frequency accuracy, `detune=` with `freq=`, `sync.freq=`, post-bus `osc freq=`, inline and block mutual-exclusion errors.
   - `dsp/reverb.rs` tests: `type=fdn` and `type=dattorro` stability/finiteness at `sr=8` and `sr=48000` across extreme `size`/`decay`/`mod`, RT60 decay accuracy check for `dattorro` (confirming `decay=2s` decays ~2× slower than `decay=1s`, not halved), unity wet RMS within **`±1.5 dB`** (`[0.84, 1.19]` linear ratio) of dry stereo pink-noise RMS at `decay=2s, size=1, damp=0.5, mod=0.2, width=1, mix=1, level=1`, `level=` scaling, and invalid `type=` error.
   - `tests/cli.rs` end-to-end WAV render tests exercising all new features together.
2. **Existing suite & examples clean:**
   - `cargo fmt --check` passes.
   - `cargo clippy --all-targets -- -D warnings` passes.
   - Full `cargo test` passes with zero failures (with any existing reverb tests audited/updated for unity wet calibration).
   - All shipped `examples/*.ln` (including `variables.ln` migrated to `||` and every reverb-using example) render cleanly via `lnc` with zero out-of-range sample errors.
3. **Documentation updated:**
   - `README.md` updated in its established book prose style to cover all eight new features accurately.
