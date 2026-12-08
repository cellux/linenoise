# Linenoise initial version implementation plan

## 1. Goal

Build `ln`, a Rust command-line synthesizer/compiler that reads a textual music score (`.ln`) and produces a WAV file next to it. Running:

```text
ln input.ln
```

must produce `input.wav`, replacing an existing file only after the source has compiled and the complete mix has rendered successfully.

The initial version focuses on a small, deterministic language with mutable text slots, sequential score processing, a sine generator, and a shared mixing buffer.

## 2. Scope and user-visible behavior

### CLI

- Implement a standard stable-Rust Cargo binary named `ln`.
- Accept one input path: `ln <input>`.
- Resolve the input path by first checking the exact path supplied. If it does not exist and has no extension, try the same path with `.ln` appended. If neither exists, report an error.
- Derive the output path from the resolved input path by replacing its extension with `.wav`; for a resolved extensionless path, append `.wav`.
- Report all source, rendering, and output errors on stderr with nonzero exit status.
- Never leave a partial output WAV at the destination. Render and validate first, then write through a temporary file and replace the destination only on success.

### Score processing

Process the score from top to bottom.

- A slot definition changes the value of that slot immediately and does not render anything.
- A command renders using the slot values and timing environment current at the command’s position.
- Later slot definitions affect only later commands.
- `bpm` and `step` changes affect only later commands; they do not alter existing slot values.
- All commands currently begin at time zero and add to the same mixing buffer. There is no command start-offset syntax yet.
- Blank lines are accepted.
- Comments are accepted when a line begins with `#`.
- Leading and trailing whitespace is accepted.
- Assignment syntax does not allow spaces around `=`.

### Global settings

Support whitespace-separated assignments such as:

```text
bpm=120 step=1b sr=48000 ch=2 bits=16
```

Defaults:

- `bpm=120`
- `step=1b`
- `sr=48000`
- `ch=2`
- `bits=16`

`sr`, `ch`, and `bits` are output settings and must be declared at most once, before the first slot definition or command (apart from blank lines, comments, and other timing assignments). `ch` initially accepts `1` or `2`; one channel is mono, while two channels contain the same signal in both channels. The first version writes signed 16-bit integer PCM and accepts only `bits=16`.

`bpm` and `step` may be defined or redefined anywhere. A duration with suffix `b` is measured in beats using the current BPM; a duration with suffix `s` is measured directly in seconds. Numeric literals may be decimal integers, decimal floats, or rationals such as `1/4`, and may be negative where meaningful. A numeric expression evaluator will support floating-point evaluation, parentheses, unary signs, `+`, `-`, `*`, and `/`; exponentiation is not required.

### Slots

Slot definitions use one to four case-sensitive base-36 characters followed by a colon:

```text
0: 01234567
123c: abc
```

Slot references are written `$N`. On a command line, the effective slot name is the command prefix followed by the referenced name. For example, `$c` on a command with prefix `123` reads slot `123c`; `$0` on an unprefixed command reads slot `0`.

Slot values are strings. A slot can be redefined at any point in the score. Undefined slots, malformed names, and invalid slot content for a parameter are compilation errors.

Sequence values auto-cycle when consumed while another sequence still produces values. Appending `|` to a slot value means “stop here, do not cycle”; after the sequence is exhausted, its final value is held. The `|` marker is not itself a value.

### Commands

Command lines have this form:

```text
:[PREFIX] COMMAND [PARAM...]
```

The prefix is zero through three case-sensitive base-36 characters. Each parameter is `NAME=VALUE`; neither name nor value contains spaces. The initial command set contains only:

```text
:sine pitch=C4+$0 amp=1
```

Unknown commands and unknown parameters are errors. `pitch` is optional and defaults to concert pitch `A4`; `amp` is optional and defaults to `1.0`.

### Sine generator

Each sine command adds its signal to the shared floating-point mix buffer.

- The command starts at time zero.
- Its duration is the longest slot-backed sequence length referenced by any command parameter, multiplied by the `step` duration active at the command line. A slot-free parameter is a one-step constant, so a command with no slot references is one step long. Shorter sequences cycle or hold to cover the command duration; a longer amplitude sequence can therefore determine the pattern length while pitch loops.
- The sine phase starts at zero at the beginning of each command and is continuous across pitch changes and rests.
- Pitch changes are abrupt at step boundaries.
- Several sine commands are layered by summing their samples into the same buffer.
- A pitch `.` value is a rest: it contributes silence for that step while oscillator phase continues advancing as if the oscillator remained active, using the most recently non-rest pitch frequency. Before the first pitched step, a leading/consecutive rest remains silent and leaves phase at zero; the first pitch begins with that phase.
- Pitch bases use standard note names, including accidentals (`C#4`, `Db3`) and the alias `C-4` for `C4`, under 12-tone equal temperament with `A4=440 Hz`. Numeric bases are also accepted and are interpreted as MIDI note numbers.
- Pitch expressions combine a note-name or MIDI-number base with expression/slot-derived semitone offsets. A slot used for pitch is interpreted as one base-36 semitone offset per step; `.` is a rest. The value is added to the pitch base.
- An `amp` slot sequence is interpreted one character per step, mapping base-36 `0` linearly to amplitude `0.0` and `z` to `1.0`; `.` is also accepted and means zero amplitude for that step. A numeric `amp` expression is a constant gain for the command. Expressions with slot references are evaluated independently at each step, so `amp=$0/2` applies the arithmetic to each per-step slot value.
- Parameter values are parsed by parameter-specific parsers. This allows the same slot string to have pitch-sequence semantics for `pitch` and amplitude-sequence semantics for `amp`.
- Sequence values of unequal lengths use the cycling/hold rules above. The longest slot-backed sequence among all command parameters determines command and piece duration; if there are no slot-backed sequences, the command is one step long.

Use sample-start timing: the first sample is `sin(0)=0`, sample `i` is evaluated at `t=i/sr`, and phase is advanced with the frequency active during each sample. Compute step boundaries from absolute times (`round(step_index * step_seconds * sr)`) to avoid cumulative drift. Use round-to-nearest when converting a total duration or boundary to samples. Require finite, positive `bpm`, `step`, and `sr` values; restrict `ch` to `1` or `2` and `bits` to `16`. Represent phase continuously in cycles to avoid discontinuities caused by floating-point angle accumulation.

### Mix and WAV output

- Render into a floating-point mix buffer at the configured sample rate.
- The mix must remain within `[-1.0, 1.0]` at every sample before PCM conversion. If any sample falls outside that range, compilation fails and no destination WAV is produced; the user must adjust amplitudes.
- Do not automatically normalize or clip.
- After validation, convert to signed 16-bit PCM and write the configured number of channels. Map `-1.0` to `-32768`, `+1.0` to `32767`, and zero to `0`. For stereo, duplicate the mono mix into left and right channels.
- Use a well-established Rust WAV crate (preferably `hound`) and a small, well-established CLI/error crate only where useful.

## 3. Proposed implementation architecture

1. **CLI layer**
   - Parse the single input path.
   - Derive the output path.
   - Map errors to concise stderr diagnostics and a nonzero exit code.

2. **Source reader and lexer**
   - Read UTF-8 text and retain line numbers.
   - Trim permitted surrounding whitespace, recognize blank/comment lines, and tokenize assignments/commands without permitting spaces around `=`.
   - Produce source-spanned tokens or line records so diagnostics identify the offending line.

3. **Parser and semantic validation**
   - Parse global assignments, slot definitions, and command lines.
   - Validate top-only and single-declaration rules for `sr`, `ch`, and `bits`.
   - Parse numeric literals, duration values, note names, slot references, and arithmetic expressions.
   - Reject unknown names, malformed syntax, invalid references, invalid setting values, and unsupported command parameters.

4. **Score evaluator**
   - Maintain mutable slots and the current timing environment.
   - Evaluate statements sequentially.
   - Resolve command-prefix-plus-reference slot names at command execution time.
   - Convert each command’s parameters into typed, step-oriented sequences and render into a shared mix buffer.

5. **Synthesis and mixing**
   - Compute command sample counts from the longest parameter sequence length and the active step duration, using absolute rounded step boundaries.
   - Generate sine samples with per-command phase state, abrupt frequency changes, rests, and parameter-specific sequence cycling/holding.
   - Grow the shared buffer as needed when commands have different durations.
   - Check every accumulated sample for the legal amplitude range.

6. **WAV writer**
   - Convert validated float samples to signed 16-bit PCM.
   - Write a temporary WAV in the output directory.
   - Atomically replace the destination only after the temporary file closes successfully; remove the temporary file on failure.

## 4. Testing strategy

Add unit and integration tests covering:

- CLI output-name derivation and stderr/nonzero behavior.
- Blank lines, comments, whitespace, assignment grammar, and line-numbered errors.
- Slot definition/redefinition and command-prefix reference resolution.
- Top-down processing, including slot changes and later `bpm`/`step` changes.
- Decimal, float, rational, negative, parenthesized, and arithmetic expressions.
- Note names, accidentals, `C-4`, A4 reference tuning, and pitch offsets.
- Pitch rests and phase continuity.
- Amplitude scalar values and base-36 amplitude sequences.
- Sequence cycling, terminal `|`, final-value holding, and unequal sequence lengths.
- Multiple commands mixed from time zero.
- Duration calculation from the longest parameter sequence length and beat/second steps, including constant-only one-step commands, the default `A4` pitch, and rounded sample boundaries.
- Mono/stereo output, sample rate, 16-bit PCM headers, and duplicated stereo content.
- Out-of-range mix rejection, invalid source rejection, and absence of a partial/replaced WAV on failure.
- A golden smoke test for `examples/first.ln` that verifies successful WAV creation and basic metadata/sample properties without depending on platform-specific floating-point byte output.
- Input fallback from an extensionless path to the `.ln` path, and output naming for both forms.

## 5. Initial project deliverables

- Cargo package and `ln` binary.
- Parser, evaluator, sine synthesizer, mixer, and WAV output modules with focused tests.
- Updated example/documentation sufficient to explain the initial syntax.
- A working implementation of `examples/first.ln` using the stated defaults and producing `examples/first.wav` when invoked from the appropriate directory.
