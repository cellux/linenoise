# linenoise

`lnc` is a small command-line score compiler. It reads a textual music score
(`.ln`) and either plays it through the system's default audio output device or
writes it to a WAV file:

```sh
lnc input.ln                     # play through the default output device
lnc input.ln -w                  # play, then replay as the file changes
lnc input.ln -o output.wav       # write a WAV file
lnc -o output.wav input.ln       # the option may come first
```

WAV output is opt-in. When `-o OUTPUTFILE` is given, `OUTPUTFILE` is used
exactly as supplied (no extension is derived or appended) and nothing is played.
The file is written atomically: the score is compiled and the complete mix is
validated before the destination is touched, so a failed compile never leaves a
partial or replaced WAV.

Watch mode is playback-only and mutually exclusive with `-o`. It compiles and
plays the score immediately, then recompiles and replays it after the file
changes; see [Watch mode](#watch-mode).

## Building

```sh
cargo build --release
./target/release/lnc examples/first.ln -o examples/first.wav
```

## CLI

- `lnc [-o OUTPUTFILE] <input>` accepts one input path and an optional `-o`.
- `lnc [-w|--watch] <input>` adds watch mode, which takes no value. `-w` and
  `--watch` are equivalent and playback-only.
- Options may appear before or after the input path.
- `-w`/`--watch` and `-o` are mutually exclusive. Repeating a watch option is a
  usage error.
- If the exact path does not exist and has no extension, `lnc` tries the same
  path with `.ln` appended. The resolved path is used for the whole watch
  session.
- With `-o`, the given path is written exactly; without it, the render is
  played through the default audio device (once, or repeatedly under `-w`).
- Missing, repeated, or valueless options, unknown options, and extra positional
  arguments are usage errors.
- Errors are reported on stderr with a nonzero exit status. In watch mode,
  per-change failures are reported the same way but do not terminate the
  process.

## The language

A score is processed from top to bottom and is divided into sequential
*patterns* by blank lines. A line whose first non-space character is `#` is a
comment and is ignored without separating patterns. Leading and trailing
whitespace is accepted. Assignments do not allow spaces around `=`.

A pattern is one or more consecutive command lines. All commands in a pattern
start together at the pattern's beginning and are mixed, so they play
concurrently. Patterns are anonymous, render exactly once, and follow one
another in source order: the next pattern begins where the previous pattern's
logical duration ends. A blank or whitespace-only line commits the open
pattern; consecutive blank lines act as a single separator and never create an
empty pattern or advance time. A blank line before the first command or at the
end of the file is harmless.

### Selections

A line whose only content is `/` or `.` (ignoring surrounding whitespace) is a
**selection marker**. Markers let one source file hold several phrases while
auditioning or rendering only part of it:

- `/` starts the selection. Audio before it is discarded; each later `/` moves
  the start forward and discards the audio collected since the previous one.
- `.` ends the selection. The first `.` terminates the score: source after it
  is neither parsed nor validated.
- With no `/` the selected interval is the prefix before the first `.`; with no
  `.` it runs from the last `/` to the end of the file; with neither marker the
  whole score is selected. The effective interval is therefore from the last
  `/` before the terminating `.` (or end of file) to that `.` (or end of file).

A marker is structural: it commits the open pattern exactly like a blank line,
so it may sit directly before or after command lines without a blank separator,
and it is never parsed as a command, setting, slot definition, or comment. A
line that contains a marker plus other text is not a marker and is parsed
normally.

Markers do not reset the score. Declarations and slot definitions before the
selection still establish the `bpm`, `step`, `scale`, `root`, `mode`, and slot
values that the selected commands see, and declarations inside the selected
interval apply to later selected patterns. Only the selected patterns are
rendered, and they begin at time zero on a fresh logical timeline, so discarded
pre-selection duration leaves no leading silence and is never synthesized. An
empty interval such as `/` followed by `.`, or a selection with no commands,
produces a valid empty render. `-o` writes only the selected render and the
default playback path plays only the selected render.

```text
bpm=120 step=1b

# Discarded lead-in.
0: 0123
: sine degree=$0 amp=0.2

/
# Selected: auditioned from a fresh timeline.
1: 4567
: sine degree=$1 amp=0.2

# Everything after this point is ignored.
.
2: 7654
: sine degree=$2 amp=0.2
```

### Global settings

Settings and slot definitions are score-global and persist across patterns.
They are whitespace-separated assignments on their own line:

```text
bpm=120 step=1b sr=48000 ch=2 bits=16
```

Defaults: `bpm=120`, `step=1b`, `sr=48000`, `ch=2`, `bits=16`,
`scale=major`, `root=C4`, `mode=0`.

- `bpm` is the tempo used to interpret beat durations. It may be changed
  between patterns and affects only later patterns.
- `step` is the duration of one step, written with a `b` (beats, using the
  current BPM) or `s` (seconds) suffix. It may be changed between patterns and
  affects only later patterns.
- `scale` selects the scale used by `degree` pitches (see below). It may be
  changed between patterns and affects only later patterns.
- `root` is the absolute MIDI pitch of scale degree `0`. It accepts the same
  complete note-base spelling as a pitch base (`C4`, `C#4`, `Db3`, `C-4`, or an
  unsigned MIDI number such as `60`) and may be changed between patterns. It is
  not range-clamped; only the final computed pitch is.
- `mode` is a finite integer that rotates the scale's step pattern (see
  below). Expressions such as `mode=1+1` are accepted; fractional, non-finite,
  or out-of-exact-range results are errors. It may be changed between patterns
  and affects only later patterns.
- `sr`, `ch`, and `bits` are output settings. Each may be declared at most once
  and only before the first slot definition or command. `ch` is `1` (mono) or
  `2` (stereo, the mono mix duplicated). Only `bits=16` is supported.

A setting or slot definition may appear before the first pattern or after a
blank line that has committed a pattern. Encountering one inside an open
pattern (after a command with no intervening blank line) is an error; insert a
blank line before it. `sr`, `ch`, and `bits` additionally may not follow the
first slot definition or command.

Durations and numeric values accept decimal integers, decimal floats, and
rationals such as `1/4`, with parentheses, unary signs, and `+ - * /`.

### Scales and modes

A scale is a list of semitone offsets within one octave, always starting at
`0`. Named scales are matched case-sensitively:

| Name | Offsets | Alias |
|---|---:|---|
| `major` | `024579b` | `M` |
| `minor` | `023578a` | `m` |
| `harmonic-minor` | `023578b` | `hm` |
| `melodic-minor` | `023579b` | `mm` |
| `major-pentatonic` | `02479` | `Mp` |
| `minor-pentatonic` | `0357a` | `mp` |
| `blues` | `03478a` | `b` |
| `chromatic` | `0123456789ab` | `c` |
| `whole-tone` | `02468a` | `wt` |
| `diminished` | `0235689b` | `dim` |

A custom scale uses the same compact offset string, for example
`scale=02479`. It must begin with `0`, use only the lowercase digits `0`
through `b`, contain strictly increasing offsets, and fit within one octave.
`scale=0` is a valid one-note scale. Unknown names and malformed custom scales
are errors.

`mode` rotates the scale's cyclic *step intervals* and rebases the result at
zero, so degree `0` is always the configured `root`. With `scale=major`:

```text
mode=0  -> 024579b  // Ionian
mode=1  -> 023579a  // Dorian
mode=2  -> 013578a  // Phrygian
```

Negative and large modes wrap by the number of notes in the scale. A one-note
scale is unaffected by its mode. To change the tonic, change `root`.

### Slots

A slot definition is one to four base-36 characters (`0-9`, `a-z`) followed by
a colon:

```text
0: 01234567
123c: abc
```

Slot values are strings and are score-global; a definition may be redefined
between patterns and later definitions affect only later patterns. A slot is
referenced with `$N`; on a command line the
effective name is the command prefix followed by the reference, so `$c` on a
command prefixed `123` reads slot `123c`.

A slot value is a sequence consumed one character per step. It cycles by
default; a trailing `|` means "stop here", after which the final value is held.
The `|` marker is not itself a value. A `.` is a rest for `pitch` and a zero
amplitude for `amp`.

Uppercase letters are reserved for future features: slot names, slot values,
command prefixes, and slot references may only use `0-9` and `a-z` for now.
Note names in `pitch` are the exception (`C4`, `A4`, and so on).

### Commands

Commands have the form `:[PREFIX] COMMAND [PARAM=VALUE ...]`. A command is
either written on its own, or preceded by a prefix token separated by at least
one space:

```text
:sine pitch=C4+$0
:123 sine pitch=C4+$c
```

The prefix is one to three base-36 characters (`0-9`, `a-z`); it may not be
glued to the command name, so `:123 sine` is valid but `:123sine` is not. The
initial version provides one command:

```text
:sine pitch=C4+$0 amp=1
```

- `pitch` (optional, default `A4`) is a note name (`C4`, `C#4`, `Db3`, or the
  alias `C-4`), a MIDI note number, or a base plus a per-step semitone offset
  expression such as `C4+$0`. A `.` is a rest. `pitch` and `degree` are
  mutually exclusive; supplying both is an error.
- `degree` (optional, alternative to `pitch`) selects a scale degree. It is a
  numeric expression or a base-36 sequence evaluated per step, and must produce
  a finite integer within `[-(2^53-1), 2^53-1]`; fractional results are errors.
  A `.` is a rest, and a slot reference that resolves to a rest propagates it.
  For degree `d` and a scale of `n` offsets, `d = 0` is the `root`, `d = n` is
  one octave above it, and negative degrees wrap downwards (Euclidean
  division). The result is configured by `scale`, `root`, and `mode`; explicit
  `pitch` is unaffected by `mode`.
- `transpose` (optional, default `0`) is a numeric semitone offset, possibly
  fractional, evaluated per step and added to the selected pitch (explicit
  `pitch`, `degree`, or the implicit `A4`). A `.` or a slot that resolves to a
  rest makes the step a rest. It participates in command-length calculation
  like any other sequence.
- `amp` (optional, default `1.0`) is a numeric expression or a base-36 sequence
  where `0` is `0.0` and `z` is `1.0`. Expressions with slot references are
  evaluated per step, so `amp=$0/2` halves each step's value.
- `dur` (optional, default `1`) is the duration of each note as a numeric
  expression or a base-36 sequence, expressed in multiples of the current
  `step`. Unlike `pitch`, `degree`, and `transpose`, a duration sequence maps
  each base-36 digit to its numeric value (`0` through `z` map to `0` through
  `35`) and `.` is not a valid value; a duration sequence may still end in `|`
  to hold its final value. `dur=$d/16` divides every resolved value by `16`.
  Every resolved duration must be finite and strictly greater than zero; zero,
  negative, rest, and non-finite results are errors, and durations are never
  clipped or normalized. `dur` is currently accepted only by `sine`.

The computed MIDI value, after transpose, is clamped to `0..127` before
frequency conversion. `root` itself is not independently clamped. A degree rest
contributes silence while preserving the oscillator phase-continuity behavior.

A command has one note per step of its longest slot-backed sequence among
`pitch`, `degree`, `transpose`, `amp`, and `dur`; this is its *natural* length. A
parameter without slots is a one-step constant, so a command with no slot
references naturally has a single note. Each note lasts `dur` times the active
`step`, defaulting to exactly one step. Note boundaries are cumulative: note `i`
starts at `round((dur_0 + ... + dur_(i-1)) * step_seconds * sr)` samples, so
fractional durations do not accumulate per-note rounding drift. A duration is
strictly positive in logical time but may still span zero samples after
rounding; such a note consumes its sequence position and logical time without
emitting samples.

Every command in a pattern starts at that pattern's beginning and sums into the
pattern's mix. The pattern's logical duration is the maximum natural logical
duration of its commands. **Commands shorter than the pattern are extended to
fill it:** their sequences (including slot values and `dur`) cycle from the
start until they reach the pattern's end, so a short line repeats under a longer
one instead of dropping out. A constant command therefore repeats one note per
step, which at the default `dur` is a continuous tone. If the final cycle would
extend past the pattern end, that note is clipped at the pattern boundary and
does not lengthen the pattern. The rendered score mixes each pattern into the
output at the cumulative logical time of all preceding patterns, measured as
`round(score_time_seconds * sr)`, so fractional pattern durations do not
accumulate rounding drift and a future effect tail can overlap the next
pattern.

The sine phase starts at zero, is continuous across pitch changes and rests, and
advances with the most recent non-rest frequency during a rest.

### Output

The float mix must stay within `[-1.0, 1.0]` at every sample. If it does not,
compilation fails and neither a WAV nor playback is produced; amplitudes are
never normalized or clipped automatically.

### WAV (`-o`)

Valid samples are converted to signed 16-bit PCM (`-1.0` -> `-32768`,
`+1.0` -> `32767`, `0` -> `0`) and written to the exact path supplied, mono or
with the mono mix duplicated into two channels.

### Playback (default)

Without `-o`, the validated mix is played through the system's default output
device. Playback requires a device configuration whose channel count and sample
rate exactly match the score's `ch` and `sr`; there is no resampling, channel
conversion, or WAV fallback. The device's native sample format is used (`f32`
preferred, then signed `i16`, then unsigned `u16`), so the `bits` setting only
affects WAV output. The command blocks until the rendered samples have been
submitted and one further silent buffer has been produced, then exits.

## Watch mode

`lnc input.ln -w` (equivalently `--watch`, before or after the input) compiles
and plays the resolved score immediately, then keeps watching that file. Watch
mode is playback-only and cannot be combined with `-o`; the input must exist at
startup, but it may be removed and recreated later.

- **Immediate stop.** The first relevant file change stops the current playback
  at once, before any recompilation. That silence is the auditory cue that the
  change was seen.
- **250 ms debounce.** Recompilation waits until the file has been quiet for a
  fixed 250 ms. Editor bursts and changes that arrive during compilation or
  playback replacement are coalesced into a single recompile of the latest
  contents.
- **Invalid edits are non-fatal.** A failed compile or a playback that cannot
  start is reported on stderr with the same diagnostics as a one-shot run
  (`lnc: path:line: message`) and leaves playback stopped, while watch mode
  keeps running. A later valid save starts playback again.
- **Removal is non-fatal.** If the file disappears, the process keeps waiting;
  a read or compile failure while it is absent is reported once, and the next
  save or recreation triggers another attempt.
- **Only the resolved file matters.** Other files in the same directory are
  ignored, while ordinary writes, atomic saves that replace the file by rename,
  and removal/recreation of the resolved file are all observed.
- **Termination.** Ctrl-C stops playback, closes the watcher, and exits
  successfully (status 0).

## Example

`examples/first.ln`:

```text
bpm=120 step=1b

0: 450.452.451.450.
1: 02
: sine pitch=C4+$0 dur=1/2 amp=0.1
: sine pitch=C3+$1 amp=0.4
```

Two concurrent lines over eight half-second steps (four seconds) at 48 kHz,
16-bit stereo. The upper line reads a soft half-step figure (E4 F4 with a
passing C4, D4, C#4, then C4) with rests between phrases. The amp-0.4 pedal is
only two notes long, so it cycles `C3 D3` to fill the pattern, demonstrating the
short-line repetition rule. Run `lnc examples/first.ln -o examples/first.wav` to
write it out.

`examples/scales.ln` demonstrates the scale-degree features: named and custom
scales, degree sequences, a `root` change, a mode, and a fractional
`transpose`.

`examples/patterns.ln` demonstrates two sequential patterns separated by a
blank line. The first is a two-step C-major third; the second is a four-step
C-major seventh an octave up, beginning where the first pattern's logical
duration ends.

`examples/selection.ln` demonstrates selection markers: a discarded lead-in, a
selected phrase begun by `/`, and a terminating `.` that allows the rest of the
file to hold unrelated material.

`examples/durations.ln` demonstrates variable note durations: a duration
sequence that shapes the length of each note, a fast arpeggio shorter than a
step, and a trailing `|` that holds the final duration.
