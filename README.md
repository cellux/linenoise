# linenoise

`ln` is a small command-line score compiler. It reads a textual music score
(`.ln`) and either plays it through the system's default audio output device or
writes it to a WAV file:

```sh
ln input.ln                     # play through the default output device
ln input.ln -o output.wav       # write a WAV file
ln -o output.wav input.ln       # the option may come first
```

WAV output is opt-in. When `-o OUTPUTFILE` is given, `OUTPUTFILE` is used
exactly as supplied (no extension is derived or appended) and nothing is played.
The file is written atomically: the score is compiled and the complete mix is
validated before the destination is touched, so a failed compile never leaves a
partial or replaced WAV.

## Building

```sh
cargo build --release
./target/release/ln examples/first.ln -o examples/first.wav
```

## CLI

- `ln [-o OUTPUTFILE] <input>` accepts one input path and an optional `-o`.
- The option may appear before or after the input path.
- If the exact path does not exist and has no extension, `ln` tries the same
  path with `.ln` appended.
- With `-o`, the given path is written exactly; without it, the render is
  played through the default audio device.
- Missing, repeated, or valueless options, unknown options, and extra positional
  arguments are usage errors.
- Errors are reported on stderr with a nonzero exit status.

## The language

A score is processed from top to bottom. Blank lines are ignored, and a line
whose first non-space character is `#` is a comment. Leading and trailing
whitespace is accepted. Assignments do not allow spaces around `=`.

### Global settings

Settings are whitespace-separated assignments on their own line:

```text
bpm=120 step=1b sr=48000 ch=2 bits=16
```

Defaults: `bpm=120`, `step=1b`, `sr=48000`, `ch=2`, `bits=16`.

- `bpm` is the tempo used to interpret beat durations. It may be changed
  anywhere and affects only later commands.
- `step` is the duration of one step, written with a `b` (beats, using the
  current BPM) or `s` (seconds) suffix. It may be changed anywhere and affects
  only later commands.
- `sr`, `ch`, and `bits` are output settings. Each may be declared at most once
  and only before the first slot definition or command. `ch` is `1` (mono) or
  `2` (stereo, the mono mix duplicated). Only `bits=16` is supported.

Durations and numeric values accept decimal integers, decimal floats, and
rationals such as `1/4`, with parentheses, unary signs, and `+ - * /`.

### Slots

A slot definition is one to four base-36 characters (`0-9`, `a-z`) followed by
a colon:

```text
0: 01234567
123c: abc
```

Slot values are strings and may be redefined at any point; later definitions
affect only later commands. A slot is referenced with `$N`; on a command line the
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
  expression such as `C4+$0`. A `.` is a rest.
- `amp` (optional, default `1.0`) is a numeric expression or a base-36 sequence
  where `0` is `0.0` and `z` is `1.0`. Expressions with slot references are
  evaluated per step, so `amp=$0/2` halves each step's value.

A command's duration is the longest slot-backed sequence length among its
parameters times the active `step`. A parameter without slots is a one-step
constant, so a command with no slot references is one step long. Every command
starts at time zero and sums into the same mix buffer.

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

## Example

`examples/first.ln`:

```text
bpm=120 step=1b

0: 01234567
: sine pitch=C4+$0
```

Eight steps of half a second each (four seconds) at 48 kHz, 16-bit stereo,
playing a C major scale over `C4`..`G4`. Run
`ln examples/first.ln -o examples/first.wav` to write it out.
