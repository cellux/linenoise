# linenoise

*A command-line score compiler and stack-based modular synthesizer in plain text.*

---

> A `.ln` file is a small, quiet thing: a few lines of numbers, letters, and
> signal names sitting in a text editor. Run `lnc` on it, and those lines turn
> into polyphonic voices, stereo filters, feedback loops, mixing buses, and
> uncompressed 16-bit audio—played straight to your speakers or written
> atomically to a WAV file.

This README is written as a book. Read it from front to back to grow from your
first sine wave into full multi-bus tracks, or jump straight to any chapter
from the contents below.

## Contents

- [Preface: Sound from Plain Text](#preface-sound-from-plain-text)
- [Chapter 1. First Sound](#chapter-1-first-sound)
- [Chapter 2. The Score and Its Timeline](#chapter-2-the-score-and-its-timeline)
- [Chapter 3. Pitch, Rhythm, and Harmony](#chapter-3-pitch-rhythm-and-harmony)
- [Chapter 4. Slots, Variables, and Scopes](#chapter-4-slots-variables-and-scopes)
- [Chapter 5. Time-Varying Signals and Modulation](#chapter-5-time-varying-signals-and-modulation)
- [Chapter 6. Inline Pipelines and Instrument Blocks](#chapter-6-inline-pipelines-and-instrument-blocks)
- [Chapter 7. Modular Patching Inside a Block](#chapter-7-modular-patching-inside-a-block)
- [Chapter 8. The DSP Catalogue](#chapter-8-the-dsp-catalogue)
- [Chapter 9. Score-Level Buses, Mixing, and Sidechaining](#chapter-9-score-level-buses-mixing-and-sidechaining)
- [Chapter 10. Rendering, Listening, and Watch Mode](#chapter-10-rendering-listening-and-watch-mode)

---

## Preface: Sound from Plain Text

Most music software asks you to draw notes on a piano roll and wire virtual
cables with a mouse. **linenoise** takes the opposite bet: a piece of music—its
rhythm, its harmony, its synthesizers, its effects rack, and its mixing
console—can live in a single readable text file with no hidden project state.

The compiler is a single binary named `lnc`. It has no interactive REPL and no
hidden side effects. You give it a `.ln` score, and it either plays the
validated mix through your system's default audio output device, watches the
file and replays it whenever you save, or writes a 16-bit PCM WAV file to an
explicit path. Everything is deterministic: render the same score twice, and
even the noise oscillators and random LFOs produce the exact same samples.

Under the hood, every sound in linenoise flows through one unified architecture.
There is no special-case hardcoded instrument—not even a built-in `sine`
command. A one-line sketch like `: osc pitch=C4 amp=0.3` compiles through the
exact same stereo stack-DSP engine as a fifty-line multi-oscillator synthesizer
with unison, feedback loops, and sidechained mix buses.

---

## Chapter 1. First Sound

### Building `lnc`

linenoise is a standard Rust crate with a small `Makefile` wrapper. Build an
optimized release binary with Cargo or Make:

```sh
cargo build --release        # or: make release
cargo build                  # or: make build (debug, opt-level 1)
```

The release binary lands at `./target/release/lnc`. Try it on the first example
score right away:

```sh
./target/release/lnc examples/first.ln -o examples/first.wav
```

### Anatomy of a First Score

Open [examples/first.ln](examples/first.ln). Eleven lines are enough to paint a
shimmering Cmaj9 arpeggio over a warm bass drone:

```text
# A first score: a shimmering Cmaj9 arpeggio over a warm bass drone.

bpm=112 step=1/2b
~bell: env attack=8ms decay=420ms:exp
~pad:  env attack=60ms decay=250ms:exp sustain=0.65 release=200ms:exp

&arp:  047b e747 | 047b ge74
&bass: 0... 7... | 9... 5...

: osc pitch=C4+&arp  dur=0.45b amp=~bell*0.32
: osc pitch=C3+&bass dur=1.9b  amp=~pad*0.24
```

Read it from top to bottom as `lnc` does:

1. `# ...` is a comment.
2. `bpm=112 step=1/2b` sets the tempo to 112 beats per minute and the default
   spacing between notes to half a beat (an eighth note).
3. `~bell:` and `~pad:` declare two time-varying envelopes—one a percussive
   one-shot pluck, the other a gated ADSR pad.
4. `&arp:` and `&bass:` declare two 16-step sequence slots of base-36 semitone
   offsets (`b` is 11, `e` is 14, `g` is 16), rests (`.`), and visual barlines
   (`|` and spaces, ignored by the compiler).
5. The two `:` lines are commands sitting next to each other with no blank line
   between them, so they form a single pattern and play concurrently. Each runs
   an oscillator (`osc`) at its chosen pitch, gate duration (`dur`), and
   envelope-shaped amplitude (`amp`).

### Running `lnc`

`lnc` has three modes of operation:

```sh
lnc input.ln                     # compile and play once on the default device
lnc input.ln -w                  # watch for saves and play after every change
lnc input.ln --watch             # equivalent long flag
lnc input.ln -o output.wav       # compile and write a WAV file (no playback)
lnc -o output.wav input.ln       # options may appear before or after the input
```

A few rules govern the command line:

- **Input path resolution.** `lnc` checks the exact path you pass first. If it
  does not exist and has no file extension, `lnc` tries appending `.ln` (so
  `lnc examples/first` finds `examples/first.ln`). In watch mode, that resolved
  path is used for the entire session.
- **Explicit WAV paths.** WAV output is always opt-in. Without `-o`, `lnc`
  never creates a `.wav` file beside your score. With `-o OUTPUTFILE`, the
  path is written *exactly* as given—no `.wav` extension is added or altered—and
  nothing is played. Writes are atomic: the complete mix is compiled and
  validated before a temporary file is renamed into place, so a failed compile
  never clobbers an existing file.
- **Mutual exclusion and usage errors.** `-w`/`--watch` takes no value and
  cannot be combined with `-o`. Repeating `-o` or `-w`/`--watch`, omitting the
  value of `-o`, passing unknown flags, omitting the input path, or supplying
  extra positional arguments are all usage errors.
- **Diagnostics.** Errors print to stderr as `lnc: path:line: message` (or
  `lnc: message` when not tied to a single line) and exit with a nonzero status.
  In watch mode, per-change errors print the same diagnostics without exiting.
- **Progress bars.** When stderr is attached to a terminal, `lnc` draws an
  in-place `Rendering [...]` bar during synthesis and a `Playing [...]` bar
  during playback. The bars are written only to a TTY: with stderr piped or
  redirected, output is completely progress-free. Press `Ctrl-C` at any time to
  cancel a render or playback; `lnc` clears the bar and exits with status `0`
  without writing a partial WAV file or printing an error.

---

## Chapter 2. The Score and Its Timeline

A linenoise score is read from top to bottom like a written script. There is no
braced block syntax for sections; instead, whitespace and a handful of sigils
give the page its shape.

### Comments, Whitespace, and Line Continuation

- Any line whose first non-whitespace character is `#` is a comment. Comments
  are ignored and never split a pattern.
- Leading and trailing whitespace on a line is ignored.
- Assignments (`NAME=VALUE`) allow no spaces around `=`, because whitespace
  separates tokens on a line.
- **Multiline continuation.** A physical line ending in an unescaped `\`
  (ignoring trailing spaces or tabs after it) joins onto the next physical line
  with a single space:

```text
: osc pitch=C4+&melody \
      dur=0.5b \
      amp=~bell*0.3
```

Three subtleties keep continuation predictable: an *even* number of trailing
backslashes (`\\`) is treated as escaped and does **not** continue; a
comment-only line (`# note \`) never continues onto the line below it; and a
dangling continuation backslash at end of file is a compile error. Error
diagnostics always report the *first* physical line of the joined logical line.

### Patterns and Concurrent Mixing

A **pattern** is one or more consecutive command lines (`: ...`). Every command
in a pattern starts together at the pattern's time zero and sums into the
pattern's stereo mix.

Blank or whitespace-only lines separate patterns. The moment `lnc` sees a blank
line after one or more commands, it commits the open pattern. Patterns are
anonymous, play once in source order, and follow one another seamlessly: the
next pattern starts at the exact logical end of the previous one. Consecutive
blank lines collapse into a single separator—they never create silent gaps or
empty patterns—and leading or trailing blank lines in a file are harmless.

Declarations (settings, variables, slots, signals, blocks, pattern blocks, and
buses) are global and may appear before the first pattern or after a blank line
that has committed a pattern. Placing a declaration directly inside an open
pattern (after a command with no intervening blank line) is a compile error;
insert a blank line first.

#### Repeating a Pattern (`repeat N`)

The final line of an open pattern may be `repeat N`, which plays that pattern
`N` times in a row:

```text
: osc pitch=C4+&riff amp=0.4
repeat 4
```

`N` is evaluated in the current scope (so `repeat $bars` works) and must be an
exact integer in `1..=10000`. `repeat` must be the last line of the pattern,
and a second `repeat`, or any command after it, is an error unless a blank line
commits the pattern first. `repeat=4` is still an ordinary variable assignment.
Each repetition is an independent pattern, so `sync=free` signals run
continuously across repeats while `sync=pattern` signals reset at each one.

#### Reusable Pattern Blocks (`%name:`)

A `%name:` block names a reusable group of commands so you can layer or repeat
a groove across sections without copy-pasting:

```text
%drums:
: kick_909 pitch=A1+&k.1 dur=1/2b amp=0.5
: hat_cl   pitch=C4+&ch.1 dur=1/4b amp=&ch.v*0.14

: %drums
: bass degree=&b1 root=A2 dur=1/4b amp=0.35
repeat 2
```

The body is one or more `: ...` commands (nested `: %other` calls are allowed)
and ends at the first blank line; a header followed immediately by a blank line
is an empty-body error. Invoking `: %name` expands those commands into the
current pattern and may pass overrides that the block's commands inherit unless
they set their own value:

```text
%chorus:
: pad pitch=$root dur=2b amp=${p.amp=0.2}

: %chorus root=D3
: %chorus root=G3 p.amp=0.26
```

Overrides accept scoped settings (`bpm`, `step`, `dur`, `root`, `scale`, `amp`,
`transpose`) and user variables. `sr`/`ch`/`bits`, the note-identity parameters
`pitch`/`degree`/`tie`, duplicate keys, command prefixes, pipes, and bus routing
are rejected. Defining `%name:` does not emit audio on its own, counts as a
music statement (so `sr`/`ch`/`bits` must precede it), and may be redefined
between patterns. Undefined calls and cyclic chains (`%a` -> `%b` -> `%a`) are
errors.

### Logical Duration, Pattern Filling, and Release Tails

Every command has two distinct lengths:

1. **Its logical duration**, which is simply the sum of its per-note `step`
   intervals. Logical duration ignores `dur` and ignores envelope or effect
   tails.
2. **Its rendered length**, which extends as far as its longest ringing voice
   or post-bus effect tail.

Within a pattern, the pattern's logical duration is the *maximum* logical
duration among its commands. **Any command shorter than the pattern is extended
to fill it:** its sequences continue cycling (or holding, if terminated with
`||`) until its cumulative `step` time reaches or passes the pattern's logical
end. A two-step bass ostinato under a sixteen-step melody therefore repeats
eight times instead of dropping out after bar one. Filling stops at the
pattern's logical end—it never repeats merely to cover another voice's release
tail.

When patterns are concatenated into the score, each pattern is mixed in at
`round(cumulative_logical_seconds * sr)` samples, and within a command note `i`
starts at `round((step_0 + ... + step_(i-1)) * sr)` samples. Because positions
are tracked cumulatively in exact seconds before rounding, fractional steps and
fractional pattern lengths never accumulate sample-rounding drift. And because
each pattern's rendered buffer is summed into the score timeline rather than
hard-clipped at the boundary, a cymbal decay, pad release, or delay echo from
pattern 1 rings naturally over the opening of pattern 2.

*(A note whose `step` is strictly positive in logical time may still span zero
samples after rounding at very low sample rates; such a note still consumes its
sequence position and logical time without emitting samples.)*

### Selections: Auditioning a Slice of the Score

When a score grows to several sections, you rarely want to listen from bar 1
every time you tweak bar 32. Two standalone **selection markers**—a line whose
only non-whitespace content is `/` or `.`—let you carve out an audition window
without commenting out half the file:

- **`/` starts (or advances) the selection.** Everything rendered before `/` is
  discarded. If several `/` markers appear, each moves the start forward, so
  only patterns after the *last* `/` survive.
- **`.` ends the selection and stops parsing.** The first `.` terminates the
  score immediately: anything below it is neither parsed nor validated, so you
  can keep rough sketches or half-finished experiments beneath a `.` without
  breaking compilation.

With no `/`, the selection starts at the top of the file; with no `.`, it runs
to end of file; with neither, the whole score is rendered.

Markers are structural: they commit any open pattern just like a blank line, so
they may sit directly against command lines without extra blank lines, and they
are never mistaken for commands, settings, slots, or comments. A line that
contains `/` or `.` alongside other text is *not* a marker.

Crucially, **markers do not reset score state.** Settings, variables, slots,
signals, blocks, and buses declared above `/` still stay in force for the
selected region, and declarations inside the selected region apply to later
selected patterns. Only the selected patterns are synthesized, and they begin
at time zero on a fresh timeline—discarded lead-ins leave no leading silence
and are never synthesized. An empty selection (such as `/` followed immediately
by `.`, or a region containing no commands) produces a valid empty render.

```text
bpm=120 step=1b

# Discarded lead-in: establishes &0, never synthesized.
&0: 0123
: osc degree=&0 amp=0.2

/
# Selected: auditioned from time zero.
&1: 4567
: osc degree=&1 amp=0.2

.
# Everything below this dot is ignored—even unfinished syntax.
&2: not yet finished (
```

---

## Chapter 3. Pitch, Rhythm, and Harmony

A note in linenoise is shaped by four musical axes: *what pitch* it plays
(`pitch`, `degree`, `transpose`), *when* it starts (`step`), *how long* its
gate stays open (`dur`), and *whether* it glides from the previous note (`tie`).

### Note Literals and Pitch

Whenever a parameter expects a pitch (`root`, `pitch`, or a note-aware DSP
parameter like `osc pitch=` or `comb pitch=`), linenoise recognizes **note
literals**:

- A case-insensitive letter `A`–`G`
- An optional accidental: `#` for sharp, `b` or `B` for flat
- An optional `-` separator alias (`C-4` is identical to `C4`)
- An integer octave number (`0`, `1`, `2`, ...)

A note literal folds directly to its MIDI note number using
`(octave + 1) * 12 + pitch_class`, where `C4 = 60` and `A4 = 69` (`440 Hz`).
Thus `C4`, `c4`, `C-4`, and `60` are identical; `C#4`, `Db4`, and `dB4` all
fold to `61`; `Bb3` and `BB3` fold to `58`.

On a command:

- **`pitch`** (optional, default `A4` / `69`) is a
  [signal expression](#chapter-5-time-varying-signals-and-modulation) evaluated
  directly as a MIDI value. Note literals, bare numbers (`60`, `60.5`), `&slots`,
  `~signals`, and arithmetic combine freely. There is no implicit `+A4` offset:
  `pitch=&0` evaluates `&0` directly as MIDI `0..35`, so write `pitch=C4+&0` to
  add offsets above middle C. A standalone `.` is a rest.
- **`degree`** (optional, mutually exclusive with `pitch`) selects a scale
  degree rather than a raw MIDI value. It is a
  [signal expression](#chapter-5-time-varying-signals-and-modulation): bare
  numbers (including fractions such as `0.5` and `1/2`), `&slots`, `~signals`,
  and arithmetic combine freely, while note literals remain `pitch`-only. The
  result must be a finite number in `[-(2^53 - 1), 2^53 - 1]`. A `.` is a rest.
- **`transpose`** (optional, default `0`) is a signal expression of semitones
  added to the selected pitch (whether from `pitch`, `degree`, or the default
  `A4`). It may be fractional (for microtonal detuning) or modulated by an
  envelope or LFO (`degree=&0 transpose=~env*12`). A `.` makes the step a rest.

The resulting MIDI value (plus any unison pitch offset) is carried unclamped
through `$pitch` so downstream math such as `$pitch-12` or `filter track=` sees
the true note; pitch-to-frequency consumers (`osc` and `comb`) clamp MIDI values
to `0..127` right before converting to Hz via `440 * 2^((midi - 69) / 12)`.

### Scales, Roots, and Modes

When a command uses `degree`, its values map into MIDI pitches through three
settings: `scale`, `root`, and `mode`.

A **scale** is a strictly increasing list of semitone offsets within one octave,
always starting at `0`. Ten named scales and their case-sensitive aliases are
built in:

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

Any other value is parsed as a **custom scale** using the same compact
base-12-style offset string (`0`–`9`, `a` = 10, `b` = 11), such as
`scale=02479` or even the valid single-note scale `scale=0`. Custom scales must
begin with `0`, use only lowercase `0`–`b`, and strictly increase. Unknown
names and malformed offset strings are errors.

**`root`** (default `C4`) sets the absolute MIDI pitch of degree `0`. It
accepts a complete note literal (`C4`, `C#4`, `Db3`, `C-4`) or an unsigned MIDI
integer (`60`), and is not independently clamped.

**`mode`** (default `0`) is any finite exact integer (expressions like
`mode=1+1` are accepted). It rotates the scale's cyclic *step intervals* left
by `mode` and rebases the result at `0`, so degree `0` always stays on `root`:

```text
scale=major mode=0  ->  024579b   # Ionian
scale=major mode=1  ->  023579a   # Dorian
scale=major mode=2  ->  013578a   # Phrygian
```

Negative and large modes wrap modulo the number of notes in the scale (so
`mode=-1` on a 7-note scale is Locrian, `mode=6`). A one-note scale is
unaffected by `mode`.

The diatonic church modes are also available directly as `scale=` names, so a
piece can say `scale=dorian` rather than `scale=major mode=1`:

| Name | Alias | Offsets |
|---|---|---|
| `ionian` | *(alias of `major`)* | `024579b` |
| `dorian` | `dor` | `023579a` |
| `phrygian` | `phr` | `013578a` |
| `lydian` | `lyd` | `024679b` |
| `mixolydian` | `mix` | `024579a` |
| `aeolian` | *(alias of `minor`)* | `023578a` |
| `locrian` | `loc` | `013568a` |
| `phrygian-dominant` | `pd` | `014578a` |

None of these names collide with a compact custom offset string, which only
accepts `0`–`9` and `a`–`b`.

For a scale of `n` notes, degree `0` lands on `root`, degree `n` lands one
octave above `root`, and negative degrees wrap downward via Euclidean division
(`degree=-1` in C major is `B3`).

Fractional degrees interpolate **piecewise-linearly in semitones** between the
two adjacent scale notes: `degree=0.5` in C major is the midpoint of `C4` and
`D4` (MIDI `61.0`), while `degree=6.5` is the midpoint of `B4` (71) and `C5`
(72). Integer degrees return the exact integer-scale pitch with no
floating-point drift, and a one-note scale simply moves a full octave per
degree. Explicit `pitch` is unaffected by `scale`, `root`, and `mode`.

### Typed Durations, `step`, and `dur`

Time in linenoise is **typed**. A duration literal is a number carrying one of
three units:

- **`b`** — beats, converted to seconds using the effective `bpm` (`amount * 60 / bpm`)
- **`s`** — seconds
- **`ms`** — milliseconds (`amount * 0.001` seconds)

Durations follow strict dimensional arithmetic:

- `duration + duration` and `duration - duration` produce a duration.
- `duration * number`, `number * duration`, and `duration / number` produce a
  duration.
- `duration / duration` produces a dimensionless number: `1s/1b` is `2.0` at
  120 BPM, and `(1b+0.5s)/2b` is `1.0`.
- `duration * duration`, `number / duration`, and `duration + number` are
  compile errors.

Every duration-accepting construct in the language shares **one** unified
duration grammar—`step`, `dur`, `env`/`adsr`/`slide` durations, `lfo period`,
`bus`/`@bus` `tail`, all scalar DSP duration parameters (`compress attack=`,
`delay max=`, `reverb predelay=`, `slew rise=`, ...), and all
[modulated DSP duration parameters](#modulated-durations) (`delay time=`,
`comb time=`, `allpass time=`, `reverb decay=`, `haas time=`):

- **`N/D<unit>`** is a tightly bound fraction literal: `1/8b`, `3/16b`, `1/2s`,
  `5/2ms`, `1.5/2b`. Because it is a single primary atom, `1b/1/8b` is
  `1b / (1/8b)` = `8`, `1b*1/8b` is `dur * dur`, and `1/2/4b` is
  `1 / (2/4b)`—rejected as `number / duration`. Write `(1/2)/4b` or `1/8b`
  instead.
- **`expr/N<unit>`** scales any numeric expression divided by a bare `N<unit>`
  literal: `(1+2)/4b`, `&n/4b`, `2*3/4b`. When the left side is itself a
  duration, the result is a dimensionless ratio: `1s/4b`, `(1b+0.5s)/2b`.
- **`(expr)<unit>`** applies a postfix unit to a parenthesized expression:
  `(1+2)b`, `((1+2)/4)b`, `(&a+1)ms`.

A parenthesized duration must not carry a second unit (`(1b)b` is a compile
error), and `1/(4b)` remains a `number / duration` error.

On a command:

- **`step`** (default `1b`) sets the onset-to-onset spacing between notes. It
  must resolve to a finite positive duration and may reference slots
  (`step=0.25b*&rhythm`) so each note carries its own rhythmic spacing.
- **`dur`** (default: the effective per-note `step`) sets the absolute duration
  from a note's onset to its gate release trigger. Like `step`, it must resolve
  to a finite positive duration and may reference slots (`dur=1b*&d/4`,
  `dur=$step/2`). Because `dur` does not affect logical duration, setting `dur`
  longer than `step` creates overlapping legato or harp-like ringing notes.

### Decibels: the `db` Suffix

Every numeric literal may carry a case-insensitive **`db`** suffix that is
converted to a linear amplitude with `10^(x / 20)`:

```text
0db      # 1.0
20db     # 10.0
-6db     # 0.501187...
+3.5dB   # 1.496235...
-.5db    # 0.944060...
```

The suffix works everywhere numbers are parsed: scalar expressions, sequence
tokens (`&a: [0db -6db -12db]`), modulated scalar and audio-rate signal
expressions (`~lfo*6db`), and timed expressions (`(-6)db*1s`). A leading sign
binds to the literal, so `-6db` is a single positive amplitude `0.5012`, while
`-(6db)` negates `1.9953`:

```text
-6db        # +0.5012 (a signed dB literal)
-(6db)      # -1.9953 (unary negation of a dB value)
1-6db       # 1.0 - 1.9953 = -0.9953 (binary subtraction)
+6db        # +1.9953
```

Postfix `(expr)db` applies the conversion to any parenthesized expression, at
both scalar and audio rate: `(-6)db` equals `-6db`, `(&a-6)db` converts each
step, and `(~lfo*6)db` converts a signal per sample. Values that overflow the
finite range (such as `10000db`) are compile-time errors.

DSP blocks that once interpreted bare numbers as decibels now take **linear**
scalars, so the `db` suffix is how you express a decibel amount:

```text
eq gain=-3db
compress threshold=-18db knee=6db
limit ceiling=-0.3db gain=3db
clip ceiling=-0.2db drive=2db
```

Numeric `db` literals only apply to numbers; note names such as `Db4` are
unaffected.

### Voices, Ties, and Rests

Every untied, non-rest note spawns a fresh, independent **voice**. Multiple
voices from the same command can overlap freely whenever `dur` exceeds `step`
or an envelope tail rings past the next onset. By default each voice's
oscillator starts at phase `0` (configurable with `osc phase=`).

- **`tie`** (command-only, default `0`) is a per-note base-36 expression where
  `0` is false and any nonzero value is true (`.` is invalid in `tie`).
- When `tie` is true, the note does **not** start a new voice; instead, it
  continues the active voice without restarting oscillator phase or envelopes,
  updating its scalar controls and driving any [slides](#slides-slide) at the tied
  onset.
- A tie group's gate closes at the **final tied note's onset plus that final
  note's `dur`**; `dur` values on earlier notes in the group are ignored.
- Starting a command with a tied note, or tying immediately after an untied
  rest, is a compile error.

A step is a **rest** whenever `pitch`, `degree`, or `transpose` is `.`, or when
any `&slot` referenced inside one of those three parameters resolves to `.` on
that step. (`amp` never creates a rest: `.` inside an `amp` slot evaluates to
`0.0`, and a bare `amp=.` is an error.)

- An **untied rest** starts no voice and leaves any already-ringing voices
  undisturbed.
- A **tied rest** keeps the active voice alive while each parameter holds
  independently: any slot or slide belonging to a resting parameter skips that
  step and holds its previous value, while envelopes keep running and
  non-resting parameters continue to update.

### Chords

`pitch=` and `degree=` can voice a **chord**—several notes launched together as
independent voices. Write the voices as comma-separated atoms (no spaces), or
name a chord with `Note:quality`:

```text
: noir_pad pitch=C3,G3,D4,Eb4 step=4b dur=4b amp=0.13
: noir_pad root=C3 degree=0,2,4,8 step=4b dur=4b amp=0.13
: stab     pitch=C3:m9 step=2b dur=1b amp=0.2
: piano    pitch=C2,C3:m9 step=4b dur=4b amp=0.14   # bass note + named voicing
```

Chords work inline and inside array slots (and combine cleanly with `-` sustains
and slides):

```text
&prog: [C3,Eb3,G3,D4 - - - | Bb2,D3,F3,C4 - - - | Ab2,Eb3,G3,C4 - - -]
: noir_pad pitch=&prog dur=1b amp=0.12

# Lane-for-lane polyphonic chord glide:
&triads: [C3:m D3:m]
: pad pitch=~glide<&triads tie=01 step=2b dur=2b amp=0.15
```

The named qualities span the usual triads, sixths, sevenths, and extensions:
`5`, `maj`/`M`, `m`/`min`, `dim`, `aug`, `sus2`, `sus4`, `6`, `m6`, `add9`,
`madd9`, `7`, `maj7`/`M7`, `m7`, `mM7`/`mmaj7`, `dim7`, `m7b5`/`hdim7`,
`7sus4`, `9`, `maj9`/`M9`, `m9`, `7b9`, `7#9`, `7b13`, `11`, `m11`, `maj7#11`,
and `13`. Matching is case-sensitive, so `M7` (major seventh) is distinct from
`m7` (minor seventh). Chord symbols belong only to `pitch=`; a named chord in
`degree=` (or in a monophonic DSP parameter such as `osc pitch=`) is an error.

The comma binds tighter than arithmetic and slides, so the chord stays whole
while the rest of the expression broadcasts across its voices:

```text
: lead pitch=C3,E3,G3+12        # every voice up an octave
: pad  pitch=~glide<C3,E3,G3    # every voice glides into place
```

A single expression may draw on **one** chord source—one literal or one
chord-valued slot. Combining two distinct chord sources (`&c1+&c2`, or
`C3:m+&c1`) is an error, but repeating the same chord slot (`&c1*2`) broadcasts
lane by lane. Untied steps may mix arities (`[E2 E2,B2]` launches one voice then
two); tied steps must share their arity, which is what makes chord glides
lane-for-lane. A tied rest on a chord (`[C3,E3,G3 .]` with `tie=01`) holds every
lane.

---

## Chapter 4. Slots, Variables, and Scopes

One of linenoise's quiet strengths is its clean separation of namespaces. Every
name is a non-empty, case-sensitive **dotted identifier** with no length limit:
one or more `[A-Za-z0-9_]+` segments joined by single `.` characters
(`melody`, `o2.wave`, `sync.pitch`, `v1.arp_a`). Leading, trailing, and doubled
dots (`.a`, `a.`, `a..b`) are rejected, and `-` always remains subtraction so
`$pitch-12` means `($pitch) - 12`.

The five sigils occupy **separate namespaces**:

| Sigil | Namespace | Declaration | Reference |
|---|---|---|---|
| *(none)* / `$` | Variables & builtins | `name=value` | `$name`, `${name}`, `${name=default}` |
| `&` | Sequence slots | `&name: 0123` | `&name` |
| `~` | Time-varying signals | `~name: env ...` | `~name`, `~name<target`, `~name>target` |
| `@` | Score-level mix buses | `@name:` | `@name`, `>>@name`, `>@name`, `send to=@name` |
| `%` | Reusable pattern blocks | `%name:` | `: %name [k=v ...]` |

Because the namespaces never collide, a variable `env`, a slot `env`, a signal
`env`, a bus `env`, and a pattern block `env` can all coexist in the same score.

### Sequence Slots (`&`)

A slot holds a compact sequence of per-step values, declared globally with `&`,
a dotted identifier, and a colon:

```text
&0: 01234567
&v1.melody: 047b.74||
&levels: z840
```

A bare `NAME: VALUE` line without a sigil is a syntax error (a bare `NAME:`
with nothing after the colon opens an [instrument block](#defining-reusable-instrument-blocks)).
A settings line whose *value* happens to contain a colon, like `seg=0.1s:lin`,
still parses as a setting because `=` precedes `:`.

A **compact** slot is a string of lowercase **base-36 digits** (`0`–`9` = 0–9,
`a`–`z` = 10–35), `.` rests, `-` sustains, and single `|` **barlines**. Spaces,
tabs, and single `|` characters are purely visual and may appear anywhere—lead
or trail a value, separate steps, or group a bar:

```text
&kick:  | 1... | 1... | 1... | 1... |
&ride:  1..1.1 1..1.1
&hold:  0 1 2 3||
```

A raw **`||`** at the very end of a slot marks it as **holding**: once the
sequence is exhausted it holds its final value instead of cycling back to the
start. `||` is only legal at the very end—an interior or leading `||`, or a run
of three or more `|`, is an error. A single trailing `|` is purely a visual
barline and does **not** hold.

Slots are global and may be redefined between patterns; later definitions affect
only later patterns.

How each character is interpreted depends on the parameter that reads the slot:

| Consuming context | Base-36 digit (`0`–`z`) | `.` |
|---|---|---|
| `pitch`, `degree`, `transpose` | `0.0` – `35.0` | Rest |
| `amp`, `osc amp=`, `gain level=` | `0.0` – `1.0` (`digit / 35.0`) | `0.0` |
| `step`, `dur`, `tie`, and all other DSP parameters | `0.0` – `35.0` | Compile error |

#### Sustains (`-`)

A **`-`** repeats the previous step's value and marks that step as a **sustain**.
At step 0, or immediately after a `.` rest, a `-` is an error.

```text
&mel: 4-76 --43 | 2--- ....
&vel: q-rs --op | n--- ....
```

In `pitch=` and `degree=`, a sustain is also an **auto-tie**: the note holds the
active voice instead of retriggering, exactly as if `tie=1` had been written.

```text
# These two commands sound identical.
&held: 4-7-
: osc pitch=C4+&held

&tied: 4477
: osc pitch=C4+&tied tie=0101
```

In every other parameter (`amp`, `transpose`, `dur`, `step`, `tie`, and DSP
slots) `-` repeats the value without tying. When a `-` meets a rest in another
slot (`pitch=C4+&a+&b` with `&a: 0-` and `&b: .0`), the rest wins and cuts the
note; a sustain that follows an overall rest simply starts a fresh note.

#### Array Slots (`[ ... ]`)

Any slot whose value starts with `[` is an **array slot**: a whitespace-separated
list of full tokens instead of single base-36 characters. Rests, sustains,
barlines, and a trailing `||` all work as in compact slots.

```text
&bass:  [D2 . . F2 . . A2 . . Ab2 . .]
&deg:   [0 - - - | -1 - - - | -2 - - - | -4 - - -]
&vel:   [0.9 0.5 0.6 0.4 ||]
&durs:  [1/2b 1/4b 1/4b | 3/4b 1/4b]
```

Tokens are read according to the consuming parameter:

| Context | Accepted tokens |
|---|---|
| `pitch` | note literals (`D2`, `F#4`), signed/unsigned numbers, chords |
| `degree` | signed/unsigned numbers, chords |
| `transpose` | signed/unsigned numbers |
| `amp`, `osc amp=`, `gain level=` | direct linear amplitudes (not divided by 35) |
| `dur`, `step`, and DSP duration mods | duration literals (`1/2b`, `250ms`) or plain numbers |
| `tie` and numeric DSP parameters | signed/unsigned numbers |

A duration token is a strict literal—`<number><unit>` or
`<number>/<number><unit>` with a `b`, `s`, or `ms` unit—or a plain number. In
`dur=` and `step=` a typed token keeps its unit and resolves beats through the
command's `bpm`; modulated DSP durations (`delay time=&d`, `comb time=`,
`reverb decay=`, `haas time=`) accept the same tokens and convert to seconds
automatically.

Slots participate freely in arithmetic: `amp=&levels/2`,
`degree=&melody+$offset`, `dur=1b*&durations/16`, `filter freq=400+&cut*100`.
Arithmetic on sequences is element-wise (each slot cycling or holding
independently), scalars broadcast across every step, and a rest propagates
through arithmetic.

#### Slot Prefixes

A command colon may carry an optional **prefix**—any dotted identifier placed
immediately after `:` and separated from the command name by whitespace:

```text
&v1_notes: 0247
&v1_vel:   z8a4
:v1_ osc degree=&notes amp=&vel
```

On a prefixed command, every `&ref` looks up `PREFIX` concatenated with `ref`
(here `v1_notes` and `v1_vel`). Prefixed lookup is exact—it never falls back to
an unprefixed slot name—and applies *only* to `&` slots, never to `$` variables
or `~` signals. Notice the spacing rule: `: osc` is unprefixed, `:v1_ osc` has
prefix `v1_`, and `:osc` or `:v1_osc` is a syntax error.

#### Natural Command Length

A command's **natural length** (before any pattern filling) is the maximum
length among every `&slot` it references—across `pitch`, `degree`, `transpose`,
`amp`, `step`, `dur`, `tie`, inside any signal expression or slide target, and
inside any DSP parameter of an inline command or instrument block. A command
referencing no slots has a natural length of one note.

### Settings, Variables, and the Builtin Registry

Settings and user variables are whitespace-separated `NAME=VALUE` assignments
on their own line, processed left to right so a later assignment overrides an
earlier one:

```text
sr=48000 ch=2 bits=16
bpm=120 step=0.5b
base=C4 offset=7
```

Fourteen names are **builtins** with fixed types, scope policies, and defaults:

| Name | Type | Scope | Modulatable | Default |
|---|---|---|---|---|
| `bpm` | number (`> 0`) | global or local | no | `120` |
| `step` | duration (`b`/`s`/`ms`) | global or local | no | `1b` |
| `sr` | integer (`> 0`) | global only | no | `48000` |
| `ch` | integer (`1` or `2`) | global only | no | `2` |
| `bits` | integer (`16`) | global only | no | `16` |
| `scale` | scale | global or local | no | `major` |
| `root` | pitch | global or local | no | `C4` |
| `mode` | integer | global or local | no | `0` |
| `pitch` | pitch | command only | yes | unbound (`A4`) |
| `degree` | number | command only | yes | unbound |
| `transpose` | number | global or local | yes | `0` |
| `amp` | number | global or local | yes | `1` |
| `dur` | duration (`b`/`s`/`ms`) | global or local | no | dynamic (`step`) |
| `tie` | base-36 truth | command only | no | unbound (`0`) |

A few strict rules protect score consistency:

- **`sr`, `ch`, and `bits`** are output settings. Each may be declared **at
  most once**, globally only, and **before** the first slot (`&`), signal
  (`~`), block (`NAME:`), bus (`@NAME:`), or command (`:`). Only `ch=1`,
  `ch=2`, and `bits=16` are supported.
- **`pitch`, `degree`, and `tie`** may only be set on a command, never
  globally.
- Every other name is a **user variable** storing its raw, unevaluated source
  text.

### Lazy Expansion, Command Scopes, and Braced Defaults

Variables expand **lazily and textually** when their value is consumed, without
inserting parentheses—so operator precedence follows the expanded text. Because
expansion is deferred until use, `x=$later` is completely valid as long as
`later` is bound before `$x` is evaluated, and `bpm=$tempo` automatically tracks
subsequent updates to `tempo`.

Every command invocation creates a fresh **local scope** chained onto the
current global scope. All `NAME=VALUE` bindings on the command—including
arbitrary helper variables that no DSP word reads directly—are installed left
to right and vanish when the command finishes. Each binding captures the scope
immediately *before* it is installed, which lets a local override reference the
outer value it shadows without creating a cycle:

```text
amp=0.8
: base=C4 offset=7 pitch=$base+$offset amp=$amp/2 | osc | gain
```

Here `amp=$amp/2` reads the global `amp` (`0.8`) to yield `0.4`, while `pitch`
reads the two local helpers `base` and `offset` installed just to its left.

When expanding an unbound builtin name, any builtin with a static default
(`bpm`, `step`, `sr`, `ch`, `bits`, `scale`, `root`, `mode`, `transpose`,
`amp`) expands to that default—so `step=$step/2` halves the inherited step.
Builtins without a static default (`pitch`, `degree`, `dur`, `tie`) are unbound
until set, so referencing `$dur` when `dur` has not been bound is an
undefined-variable error.

Two **braced forms** delimit a variable name cleanly and provide lazy defaults:

- **`${name}`** is equivalent to `$name` (useful when adjacent to identifier
  characters).
- **`${name=default}`** expands `name` if it is bound in the scope chain (or
  has a static builtin default); otherwise it expands `default` in the current
  scope. The default is evaluated *only* if needed, so an undefined variable
  inside a shadowed default is harmless. Braces nest cleanly (`${a=${b=1}}`),
  and because `NAME=VALUE` splits at the first `=`, `wave=${o2.wave=saw}`
  parses as parameter `wave` with value `${o2.wave=saw}`. Empty names (`${}`),
  empty defaults (`${a=}`), and unclosed `${` are compile errors.

Duplicate parameter names in one command, undefined variables, and circular
references are all reported with an **evaluation backtrace** listing every
traversed variable and its source line (`$a (line 2) -> $b (line 3)`).

---

## Chapter 5. Time-Varying Signals and Modulation

Static notes only take you so far. Musical sound moves: amplitudes swell and
decay, pitches bend between tied notes, filter cutoffs shimmer with an LFO.
linenoise models all of these with **signals** (`~NAME:`) and **signal
expressions**.

### Signal Expressions

A **signal expression** is an arithmetic expression over numbers, note literals
(when in a note-aware context like `pitch`, `osc pitch=`, `osc sync.pitch=`, or
`comb pitch=`), slot references (`&name`), and signals (`~name`), combined with
unary `+`/`-`, binary `+ - * /`, and parentheses:

```text
pitch=C4+~env*12
amp=(1-~e1)*0.5
transpose=~vib*0.3+~env*12
pitch=~glide<(C4+&0)+~vib*0.15
degree=~glide<&melody+~env*2
```

Signal expressions are accepted in four command parameters (`pitch`,
`degree`, `transpose`, `amp`), in every modulatable DSP parameter inside inline
commands and instrument blocks (pre-bus; post-bus and `@bus:` accept `~lfo`,
`~ramp`, and taps, but not voice-bound signals), and on standalone `~...`
signal-push lines inside blocks. Using `~` in a non-modulatable command
parameter (`bpm`, `step`, `dur`, `tie`), a scalar DSP parameter, a slide target,
or a signal constructor argument is a compile error.

**Division safety.** Division by zero and non-finite results are always compile
errors. Pure scalar/slot subexpressions (including slide targets and mixed
expressions like `~env/0`) are checked eagerly when the command is
materialized—so `1/0` fails even on a rest or zero-sample step. Every runtime
division is also checked per sample, so `amp=0.5/~env` fails if `~env` hits
zero.

### Declaring Signals (`~`)

A signal is declared globally with `~`, a dotted identifier, a colon, and a
constructor body:

```text
~env:   env attack=10ms:lin decay=120ms:exp sustain=0.65 release=200ms:exp
~pluck: env attack=5ms hold=20ms decay=350ms:exp
~glide: slide dur=80ms:lin
~vib:   lfo shape=sine rate=5.5hz sync=key
```

The recognized constructors are `env`, `adsr` (an exact alias for `env`),
`slide`, `lfo`, and `ramp`. At parse time, `lnc` checks that the body is
non-empty and begins with one of those names. Everything inside the body—including `$`
variable expansion and parameter validation—is resolved **lazily** in the
command's scope when a command uses `~NAME`. Signals may be redefined between
patterns (affecting later patterns), may not appear inside an open pattern, and
count as music statements (so `sr`/`ch`/`bits` must precede them).

Every voice instantiates its own independent signal state, so one `~env` or
`~glide` definition can drive dozens of overlapping polyphonic voices without
bleeding state between them.

### Envelopes (`env` / `adsr`)

`env` (and its alias `adsr`) builds an envelope from up to five parameters in
any order:

- **`attack`** — duration with optional `:CURVE` (`lin`, `exp`, `in`, or `s`, default `lin`), default `0s`
- **`hold`** — plain duration (no `:CURVE` suffix), default `0s`
- **`decay`** — duration with optional `:CURVE`, default `0s`
- **`sustain`** — any finite number (need not stay in `[0, 1]`)
- **`release`** — duration with optional `:CURVE`, default `0s`

All segment durations must be finite and non-negative (`>= 0s`, no slot
references). Curves are named `lin` (linear), `exp` (endpoint-safe ease-out,
`(1 - e^(-5t)) / (1 - e^(-5))`), `in` (its exact ease-in mirror,
`(e^(5t) - 1) / (e^5 - 1)`), and `s` (a smooth cosine S-curve,
`0.5 * (1 - cos(pi t))`). All four land cleanly on exact endpoints:

```text
~swell: adsr attack=2s:in decay=0s sustain=1 release=1.5s:exp
~glide: slide dur=1/2b:s
```

Which parameters you supply selects one of three **envelope families**:

1. **One-shot** (`decay`, with optional `attack` and `hold`; no `sustain`, no
   `release`): traces `0 -> 1 -> 1 -> 0` over `attack -> hold -> decay` and
   ignores the voice gate completely. Shapes: `D`, `AD`, `HD`, `AHD`.
2. **Gated decay-sustain** (`decay` and `sustain`, with optional `attack`,
   `hold`, and `release`): rises to `1`, holds, decays to `sustain`, holds
   `sustain` until the gate closes at `dur`, then releases from the current
   value to `0` over `release` (default `0s`, dropping immediately at gate-off).
   Shapes: `DS`, `ADS`, `HDS`, `AHDS`, `DSR`, `ADSR`, `HDSR`, `AHDSR`.
3. **Gated attack-release** (`release` without `decay`, with optional
   `attack`): rises to `1.0` (implicit `sustain = 1.0`), holds until the gate
   closes, then releases to `0`. Shapes: `R`, `AR`.

Combinations outside these three families—an empty `env`, `hold` or `sustain`
without `decay`, `decay` and `release` without `sustain`, or `attack` with
neither `decay` nor `release`—are compile errors when consumed. If a gated
voice's gate closes early (during attack, hold, or decay), release begins
immediately from the exact level reached at `t = gate`.

#### How Envelopes Extend Voice Lifetime

A voice always lives at least until its `gate` (`dur` of the final note in a
tie group). In addition, whenever a voice's **amplitude path**—specifically any
pre-bus `gain level=` (including bare `gain`, which reads `$amp`) or `osc amp=`
—references one or more envelopes (directly, via `$amp`, or propagated through
intra-block signal taps and stack splits), the voice extends to the longest
active envelope duration among them:

- For a **gated** envelope: `gate + release`
- For a **one-shot** envelope: `attack + hold + decay` (so a long pluck tail
  rings past a short gate, while a short pluck still keeps the voice alive
  until `gate`, outputting `0` once finished)

Envelopes used only in `pitch`, `degree`, `transpose`, or non-amplitude DSP
parameters (like filter cutoff) do not extend voice lifetime on their own,
though they keep evaluating for as long as the voice remains alive.

### Slides (`slide`)

A `slide` smoothly interpolates between consecutive targets across tied notes.
It takes a single required parameter, `dur`, which must be a finite **strictly
positive** duration with an optional `:lin`, `:exp`, `:in`, or `:s` curve:

```text
~glide: slide dur=80ms:exp
```

Slides are applied inline with a direction operator (`<` or `>`):

- **`~s<target` (arriving slide):** on a tied note, starts `dur` *before* the
  tied onset and arrives at `target` right at the onset. Must fit between the
  previous onset and the current onset.
- **`~s>target` (departing slide):** on a tied note, starts *at* the tied onset
  and reaches `target` after `dur`. Must finish before the next onset—or before
  the voice's gate release on the final note of the tie group.

On the first note of a voice (and on any untied note), a slide resolves
directly to its target with no interpolation. On a tied rest, the slide holds
its preceding target.

**Tight binding.** A slide operator is parsed as a primary atom, tighter than
`*`, `/`, `+`, or `-`:

```text
pitch=~glide<C4+&0       # means (~glide<C4) + &0
pitch=~glide<(C4+&0)     # slides to the compound target C4+&0
amp=~glide<(1/2)         # slides to 0.5 (without parens, (~glide<1)/2)
pitch=~s1<&a+~s2<&b      # two independent slides summed together
```

A slide target is a scalar/slot expression in the consuming parameter's type
(note-aware inside `pitch`) and may not contain `~` signals or taps. It may also
be a **chord**, in which case every voice glides lane-for-lane:

```text
pitch=~s<C3,E3,G3     # glide a voicing into the triad
pitch=~s<&prog        # glide through a chord-valued slot
```

A one-element (scalar) target broadcasts to every lane. Applying `<`/`>` to an
`env`, `lfo`, or `ramp`, or using a `slide` without `<`/`>`, is a compile error.

### Low-Frequency Oscillators (`lfo`)

A top-level `~name: lfo ...` declares a **stateless, bipolar** (`[-1.0, 1.0]`)
waveform evaluated in O(1) from voice or score time:

```text
~vib:   lfo shape=sine rate=5.5hz phase=0 sync=key
~wob:   lfo shape=tri period=1/2b sync=free
~drift: lfo shape=rand.smooth period=2b sync=free seed=42
```

Parameters (all constant scalars/durations—no `&` slots or `~` signals):

- **`shape`** (required): `sine`, `tri`, `saw`, `square`, `rand.step`
  (piecewise-constant uniform random value per integer cycle), or `rand.smooth`
  (cosine-interpolated between consecutive integer cycles).
- **`rate`** or **`period`** (exactly one required, strictly positive):
  - `rate` is frequency in Hz, with an optional trailing lowercase `hz` suffix
    (`5.5`, `5.5hz`, `1/2hz`).
  - `period` is a duration using the unified duration grammar
    (`1/2b`, `1/4b+1/8b`, `(1+2)/4b`, `250ms`, `0.5s`).
- **`phase`** (default `0`): initial cycle offset wrapped into `[0, 1)`.
- **`sync`** (default `key`):
  - `key` restarts at every voice onset (`phase + elapsed * freq`).
  - `free` runs continuously on score time (`phase + score_time * freq`),
    staying phase-locked across overlapping voices and sequential selected
    patterns while resetting at a `/` selection boundary.
  - `pattern` restarts at the beginning of every pattern (`phase +
    pattern_time * freq`), so each step-aligned pattern—including each `repeat
    N` repetition—gets an identical LFO sweep.
- **`seed`** (default `0`, exact integer): deterministic seed for `rand.step`
  and `rand.smooth` derived from `(seed, cycle)`.

An `lfo` never extends voice lifetime on its own and cannot be used with `<`/`>`
slide syntax. *(If you need an LFO whose rate itself is modulated at audio rate,
Chapter 7 introduces the stateful `lfo` DSP word inside blocks.)*

### Ramps (`ramp`)

A `ramp` is a one-shot control signal: it interpolates once from `from` to `to`
over `dur`, then holds `to`. It is the natural way to open a filter, raise an
amplitude, or sweep a parameter across a phrase.

```text
~open:  ramp dur=2b from=0.2 to=1 sync=pattern
~sweep: ramp dur=500ms:exp from=200 to=8000 sync=free
```

Parameters:

- **`dur`** (required, strictly positive): a duration with an optional
  `:lin`/`:exp`/`:in`/`:s` curve (default `lin`).
- **`from`** / **`to`** (default `0` and `1`): finite scalars.
- **`sync`** (default `pattern`): `key`, `free`, or `pattern`, selecting the
  clock exactly as for `lfo`.

For `t <= 0` a ramp returns `from`; for `t >= dur` it holds `to`. Like an
`lfo`, a `ramp` is a control modulator—it does not extend voice lifetime—and it
cannot be used with `<`/`>` slide syntax.

---

## Chapter 6. Inline Pipelines and Instrument Blocks

Up to now we have written simple `: osc ...` lines. Now let us pull back the
curtain: **every command in linenoise is a stereo stack-DSP program.** There is
no separate "simple mode" and "advanced mode"—only a spectrum from one-line
inline pipes to reusable multi-section synthesizers.

### Inline Commands and the `|` Pipe

A command line invokes one of three forms:

1. **A named instrument block:** `: lead degree=&m amp=0.3`
2. **A single-stage inline stack block**, beginning with a reserved DSP/stack
   word or one of the sigils `$`, `~`, `<`, `@`:
   `: osc wave=saw pitch=C4 amp=0.3`
3. **An inline `|`-piped chain** combining stages from left to right:

```text
: osc wave=saw degree=&m | filter freq=800 q=2 | gain >>@verb
: degree=&m amp=&vel | osc wave=saw | fold drive=3 | gain
: osc pitch=C4 amp=0.3 | bus unison=2 spread=0.6 | delay time=1/8b mix=0.3 | gain
```

Inside any inline command, named block, or `@bus:` block, `|` splits a physical
line into consecutive stack stages—a piped line produces bit-identical audio to
writing those stages on separate lines. Empty pipe segments (`| osc`, `osc |`,
`osc | | filter`) are compile errors.

#### First-Stage Hoisting vs Leading Assignment Segments

How do command-level builtins like `pitch`, `degree`, `dur`, `step`, or `amp`
get installed when you write a concise one-liner?

- **On a single-stage or piped inline command starting with a reserved word**,
  any parameter on the **first stage** that names a builtin (`bpm`, `step`,
  `scale`, `root`, `mode`, `pitch`, `degree`, `transpose`, `amp`, `dur`, `tie`)
  is **hoisted** into the command scope; all other parameters stay on the DSP
  word. **`osc` has one deliberate exception: `amp=` always stays on `osc`.**
  That way `: osc wave=saw pitch=C4+&0 amp=&vel` sets the command pitch (with
  rests, ties, and slides) while `amp=&vel` directly scales the oscillator.
- **On a piped command starting with a named block** (e.g.
  `: lead degree=&m cutoff=800 | filter freq=$cutoff`), **all** parameters on
  the first stage are hoisted into the command scope before the block runs.
- **With a leading assignment segment**, every token before the first `|` is a
  `NAME=VALUE` binding installed directly into the command scope, and stage 1
  does **not** hoist—every DSP word keeps all of its own parameters:

```text
: pitch=C4 amp=~env*0.4 cutoff=900 | osc wave=saw pitch=$pitch+12 | filter freq=$cutoff | gain
```

Here `pitch=C4` sets the command pitch, while `osc`'s `pitch=$pitch+12` stays
on `osc` instead of overwriting the command pitch.

Command-level bus routing (`>>@bus`, `>@bus`, `>@bus*EXPR`) on an inline
command must appear at the very end after the final stage (and after any final
tap, e.g. `: osc | gain >x >>@verb`). Placing bus routing anywhere earlier in a
chain is a compile error.

*(Note: `sine` is not a built-in command. `: sine` reports `unknown command
'sine'` unless you define a `sine:` block yourself.)*

### Bare `gain` vs Explicit `gain level=`

The `gain` word scales the top stereo frame on the stack:

- **`gain level=EXPR`** evaluates `EXPR` with amplitude-kind slot lookup
  (`SeqKind::Amp`: `0`–`z` map to `0.0`–`1.0`, `.` is `0.0`), matching
  `osc amp=`.
- **Bare `gain`** (no `level=`) is context-sensitive:
  - In a **pre-bus** section, it multiplies by the command's voice `$amp` track
    (global `amp=`, leading `amp=... |`, or `: block amp=...`) and propagates
    voice lifetime from any envelope in that `amp`. It reads the *command's*
    voice amp track directly, never a block-local `amp=` helper variable (use
    `gain level=$amp` if you rebound `amp` locally).
  - In a **post-bus** section or inside a **`@bus:`** block, bare `gain`
    defaults to unity (`1.0`).

`gain` is never inserted implicitly. Watch out for double-scaling when mixing
`osc amp=` with bare `gain`: with a global `amp=0.5`, `: osc pitch=C4 amp=0.3
| gain` multiplies by `0.3` at `osc` and `0.5` at `gain` (`0.15` total). Use a
leading segment (`: amp=0.3 | osc pitch=C4 | gain`) when you want a single
amplitude control at `gain`.

### Defining Reusable Instrument Blocks

When a sound deserves a name, define a **stack instrument block** with a bare
`NAME:` header (empty remainder after the colon):

```text
bass:
cutoff=${cutoff=600}
osc wave=saw pitch=$pitch detune=0.08
filter type=lp24 freq=$cutoff q=2 drive=0.2 track=0.5
gain
bus unison=2 detune=0.12 spread=0.6 tail=2s
distort type=soft drive=0.3 level=0.45

: bass pitch=C2 amp=0.3
: bass pitch=G2 amp=0.3 cutoff=900
```

Block rules in detail:

- **Names.** Any dotted identifier that is not a reserved word (built-in DSP
  words, stack words, `bus`, `send`, `repeat`, or score builtins). User blocks
  may be named `sine`, `kick`, `synth.lead`, etc.
- **Delimiters.** Blank lines and `#` comments immediately after `NAME:` are
  skipped until the first body line; once started, `#` comments inside the body
  do not end it, and the block ends at the next blank line, selection marker
  (`/` or `.`), or end of file. A header with no body lines is an
  `"empty block definition"` error.
- **Body lines.** Each line (or `|`-separated segment) is one of:
  - Local helper assignments (`a=1 b=$pitch-12`), visible to later lines in
    this block.
  - A DSP word or sub-block call (`WORD [NAME=VALUE ...] [>T | >>T]`).
  - A signal push (`$...` / `~...`), feedback push (`<NAME`), or bus read
    (`@NAME`).
  - Commands (`:`), slots (`&`), signals (`~NAME:`), and nested `NAME:` headers
    are rejected inside a block.
- **Forbidden block-local names.** Score/timing builtins (`sr`, `ch`, `bits`,
  `bpm`, `step`, `scale`, `root`, `mode`, `dur`, `tie`, `degree`) cannot be
  bound on block-local assignment lines, passed as sub-block arguments, or used
  as tap names. (By contrast, `pitch` and `amp` *may* be bound as block-local
  helpers or tap names, and built-in DSP words keep their own parameter names
  such as `crush bits=8`.)
- **Scope and redefinition.** Blocks are global, mark the score as having begun
  music (so `sr`/`ch`/`bits` must precede them), and may be redefined between
  patterns to affect later patterns. Bodies, stack effects, and recursion are
  validated lazily when invoked, so helper blocks may forward-reference one
  another.
- **`$pitch` and `$amp` inside blocks.** At block entry, `$pitch` resolves to
  the command's compiled voice pitch track (`pitch`/`degree` + `transpose` +
  unison offset) and `$amp` resolves to the command's compiled voice amp track.
  They may appear in any pre-bus modulatable expression (including helpers and
  sub-block arguments), but using them in a scalar parameter, a slide target,
  or any post-bus expression is a compile error.

#### Calling Sub-Blocks

A block body can invoke another user-defined block just like a built-in DSP
word, optionally passing `NAME=VALUE` arguments:

```text
warm_saw:
osc wave=saw pitch=$pitch detune=${det=0.06}
filter type=lp12 freq=${fc=1500} q=1.2

lead:
warm_saw fc=2400
gain
```

Sub-blocks inline directly against the caller's stereo stack (so a sub-block can
consume frames pushed by the caller and leave any number of frames on the
stack). Sub-blocks may not contain `bus`, may not recurse directly or
indirectly (cycles report the call chain `a -> b -> a`), and have isolated
tap/feedback scopes (`>x`/`<x` do not leak across sub-block boundaries, though
passing a tapped signal as an argument like `sub in=$x` works).

### The Stereo Stack

Every frame on the stack is a stereo pair `[L, R]` of `f64` samples (mono
generators like `osc` and `lfo` push `[v, v]`). Every word has a fixed static
stack effect verified at compile time:

| Word | Stack effect | Parameters & behavior |
|---|---|---|
| `dup` | `( a -- a a )` | Duplicate top stereo frame |
| `drop` | `( a -- )` | Discard top frame |
| `swap` | `( a b -- b a )` | Swap top two frames |
| `over` | `( a b -- a b a )` | Copy second frame to top |
| `rot` | `( a b c -- b c a )` | Rotate top three frames |
| `add` | `( a b -- a+b )` | Sum channels `[aL+bL, aR+bR]` |
| `sub` | `( a b -- a-b )` | Subtract `[aL-bL, aR-bR]` |
| `mul` | `( a b -- a*b )` | Stereo ring modulation `[aL*bL, aR*bR]` |
| `mix` | `( a b -- out )` | `balance` (Mod, def `0.5`, `[0, 1]`): `(1-bal)*a + bal*b` |
| `gain` | `( a -- out )` | `level` (Mod-Amp, or voice `$amp` pre-bus / `1.0` post-bus) |
| `osc` | `( -- sig )` / `( mod -- sig )` | Consumes 1 frame only when `fm=` is present |
| `sh` | `( in trig -- out )` | Triggered sample-and-hold |
| `lr.split` | `( stereo -- L R )` | Split into two mono frames |
| `lr.merge` | `( L R -- stereo )` | Merge two mono frames into stereo |
| `ms.split` | `( stereo -- M S )` | Split into Mid and Side mono frames |
| `ms.merge` | `( M S -- stereo )` | Reconstruct stereo `[M+S, M-S]` |
| `send` | `( a -- a )` | Post-bus / `@bus:` only; copy scaled audio into a bus |
| `bus` | `( a -- a )` | At depth 1, max once; transition from per-voice to command bus |
| *(all other DSP)* | `( a -- out )` | Except `lfo`, which is `( -- sig )` |

A voice-only block (no `bus`) must end with stack depth `1`. Each untied note
runs the entire block independently and adds its output to the pattern mix.

### `bus`, Unison, and Post-Bus Tails

Inserting `bus` splits a block into two sections:

1. **Pre-bus (per-voice):** runs independently for every note voice (and every
   unison sub-voice). Must reach `bus` with stack depth `1`.
2. **Post-bus (per-command):** sums all voices and unison sub-voices into one
   stereo command bus, starts at stack depth `1`, and must end at stack depth
   `1`. Voice-only constructs (`&slots`, `~env`/`~adsr`/`~slide`, `$pitch`,
   `$amp`, pre-bus taps, `filter track=`) are forbidden after `bus`, while
   `~lfo`, `~ramp`, post-bus taps, stateful `lfo`, `send`, and `@bus` reads are
   all welcome.

`bus` may appear at most once in a block, cannot carry a tap suffix (`bus >x`
is an error), and cannot appear inside a sub-block or a `@bus:` strip. Its
scalar parameters configure polyphonic **unison** and tail length:

| Parameter | Type & Range | Default | Effect |
|---|---|---|---|
| `unison` | integer `1..16` | `1` | Number of sub-voices per note |
| `detune` | number `>= 0` | `0` | Total detune span in semitones; sub-voice `k` shifts by `u_k * detune / 2` |
| `spread` | number `-1..1` | `0` | Stereo pan spread; sub-voice `k` pans to `u_k * spread` (unity-preserving balance law) |
| `phase` | number (cycles) | `0` | Adds `k * phase / N` to each oscillator's initial phase |
| `transpose` | number (semitones) | `0` | Additional pitch offset applied to sub-voices `k >= 1` (e.g. `12` for octave stack) |
| `tail` | duration `>= 0s` | `10s` | Maximum post-voice tail ceiling |

Here `u_k = 2k / (N - 1) - 1` (or `0` when `N = 1`), and each sub-voice is
scaled by `1 / N` before summing so unison never explodes your mix headroom.

After the last voice ends, a post-bus section keeps running until both main
channels (and any `send` outputs) have stayed within `[-1e-5, 1e-5]` for more
than `max(round(0.1 * sr), sum_of_chain_delay_samples) + 1` consecutive samples
(or until the `tail` ceiling is reached), after which trailing silence is
trimmed. A short pluck into a long delay or reverb therefore rings out cleanly
into subsequent patterns without being abruptly truncated.

---

## Chapter 7. Modular Patching Inside a Block

A pure stack is tidy for linear chains, yet real synthesis thrives on
cross-modulation: an envelope follower ducking a filter, an oscillator
modulating its own phase, a sample-and-hold stepping a resonator. linenoise
brings full modular patching into blocks with four compact tools.

### Intra-Block Taps (`>name` and `>>name`)

Append a trailing **`>name`** (peek: keep the frame on the stack) or
**`>>name`** (pop: remove the frame from the stack) to any word, signal push,
feedback push, or bus read line:

```text
osc wave=saw pitch=$pitch >raw
filter type=lp24 freq=600+$raw*300
```

- The binding takes effect on **subsequent lines only**, so `osc pitch=$pitch
  >pitch` reads the incoming `$pitch` before rebinding it.
- Every tap allocates a fresh write-once slot, so re-tapping a name later never
  corrupts an earlier lazy reference.
- Inside a modulatable DSP parameter (`freq=600+$raw*300`), `$raw` evaluates to
  the **mono downmix** `0.5 * (L + R)` of the tapped stereo frame—giving you
  sample-accurate audio-rate modulation with zero stack gymnastics.
- On its own line, a bare `$raw` pushes the **full stereo frame** back onto the
  stack.
- Taps are local to the section (`pre-bus` vs `post-bus`) and sub-block that
  creates them. Using a pre-bus tap after `bus`, or using any tap where a
  scalar value is required (like `bus unison=$x` or `delay spread=$x`), is a
  compile error.

### Signal Pushes (`$...` and `~...`)

A standalone line starting with `$` or `~` evaluates a signal expression and
pushes it onto the stack (a bare `$tap` pushes its full stereo frame; any other
expression pushes `[v, v]`):

```text
~env*0.5 >mod       # push an envelope expression and tap it
$mod                # push the tapped signal back onto the stack
```

Signal pushes participate in voice-lifetime propagation: if you push `~env`,
process it through `slew` or arithmetic, tap it into `>shaped`, and feed
`$shaped` into `gain level=$shaped`, the voice still extends to cover `~env`'s
tail.

### One-Sample Feedback (`<name`)

A standalone **`<name`** line pushes the **previous sample's** stereo frame of
tap `name` (silence `[0, 0]` on sample 0). Every `<name` must have a matching
`>name` or `>>name` in the same block section or sub-block:

```text
pluck:
osc pitch=$pitch >x
<x                  # previous sample of the oscillator
sub                 # first-order differentiator
slew rise=1ms fall=20ms
gain
```

One-sample feedback unlocks self-FM (`<out` fed into `osc fm=`), custom
resonant loops, and Karplus-Strong-style patches—all with static validation and
deterministic sample-by-sample execution.

### Stateful CV Words (`lfo`, `slew`, `sh`, `follow`)

Inside blocks (pre-bus, post-bus, or `@bus:`), four control-voltage words let
you sculpt modulation at audio rate:

- **`lfo`** `( -- sig )` is a *stateful* oscillator whose `rate` (in Hz) is a
  full modulatable signal expression, so an envelope, another LFO, or an audio
  tap can sweep its speed smoothly without phase jumps.
- **`slew`** `( a -- out )` smooths sharp jumps with independent `rise` and
  `fall` lag times (`fall` defaults to `rise`; `0s`/`0s` is an exact identity).
- **`sh`** `( in trig -- out )` latches the stereo `in` frame whenever the mono
  downmix of `trig` crosses `threshold` upward (its previous trigger starts at
  `0.0`, so a trigger beginning above `threshold` latches on sample 0).
- **`follow`** `( a -- out )` tracks the stereo-linked peak envelope of its
  input with `attack` and `release` times, outputting a unipolar `[env, env]`
  signal you can tap into a filter or waveshaper.

### Modulated Durations

Five delay-based parameters—**`delay time`**, **`comb time`**, **`allpass
time`**, **`reverb decay`**, and **`haas time`**—accept full signal expressions
using the same unified duration grammar as every other duration parameter:
`N/D<unit>` literals (`1/8b`, `3/16b`, `1/2s`, `5/2ms`), expression-scaled
fractions (`(1+2)/4b`, `~lfo/4b`), postfix units (`(1+2)b`), and `dur / dur`
ratios, with the same explicit-unit checks (`duration * duration`,
`number / (duration)`, and `(duration)<unit>` are rejected). Unitless numbers
and signals represent seconds, so audio taps and LFOs compose naturally:

```text
delay time=1/8b+~lfo*4ms feedback=0.35 mix=0.4
comb  time=5ms+~env*1ms damp=0.4
haas  time=12ms*~lfo mix=0.5
```

When `delay time` is constant, `delay` keeps a tight buffer and linear
interpolation; when modulated, it sizes the buffer from `max` (default `2s`,
plus `|spread|`) and reads with Catmull-Rom cubic interpolation for smooth,
click-free pitch sweeps.

### Stereo Stack Workflows (`lr.split` and `ms.split`)

To process the Left and Right channels—or the Mid (sum) and Side (difference)
components—independently, split a stereo frame into two mono frames on the
stack, process the top (or `swap` to process the other), and merge back:

```text
ms.split                         # ( stereo -- M S )
filter type=hp12 freq=250 q=0.7  # high-pass only the Side
ms.merge                         # ( M S -- stereo )
```

`lr.split` followed directly by `lr.merge` (and `ms.split` followed by
`ms.merge`) is an exact identity, and voice-lifetime envelope tracking
propagates cleanly across both branches.

---

## Chapter 8. The DSP Catalogue

Every DSP word below follows two uniform parameter conventions:

- **Scalar** parameters must be constant (no `~` signals, `&` slots, `$pitch`,
  `$amp`, or taps) and reject out-of-domain values at compile time.
- **Mod** parameters accept full signal expressions (pre-bus: slots, envelopes,
  LFOs, slides, taps, `$pitch`/`$amp`; post-bus/`@bus:`: LFOs and post-bus
  taps). Unless marked *strict* (stability-critical feedback bounds), Mod
  parameters clamp smoothly to their safe domain so modulation never aborts a
  render.
- **Slot lookup in DSP parameters:** `osc amp=` and `gain level=` read `&slot`
  as amplitudes (`0`–`z` → `0.0`–`1.0`, `.` → `0.0` in compact slots, direct
  linear gains in array slots); modulated duration parameters (`delay time=`,
  `comb time=`, `allpass time=`, `reverb decay=`, `haas time=`) also accept
  typed duration tokens in array slots (`[1/8b 1/4b 250ms]`); all other pre-bus
  Mod parameters read `&slot` as numeric values (`0`–`z` → `0`–`35` in compact
  slots, signed/decimal numbers in array slots; `.` is an error).

### Generators

#### `osc` — Band-limited oscillator & noise
*Stack:* `( -- sig )`, or `( mod -- sig )` when `fm=` is supplied.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `wave` | Scalar | `sine` | `sine`, `tri` (PolyBLAMP), `saw` (PolyBLEP), `pulse` (PolyBLEP), `noise` (white), `pink` (7-stage Kellet), `brown` (leaky integrated) |
| `pitch` | Mod (note-aware) | voice `$pitch` | Required after `bus` / in `@bus:`; clamped to `0..127` MIDI before Hz conversion; mutually exclusive with `freq` |
| `freq` | Mod | *(off)* | Unitless frequency in Hz (`freq=440`, `freq=200+&cut*10`); bypasses `midi_to_freq` and works post-bus; mutually exclusive with `pitch` |
| `pw` | Mod | `0.5` | Clamped `[0.01, 0.99]` (and tightened near Nyquist to avoid PolyBLEP overshoot) |
| `detune` | Mod | `0` | Semitones (`>= 0`); splits into two sub-oscillators at `±detune/2` |
| `phase` | Scalar | `0` | Initial phase in cycles wrapped `[0, 1)`, or literal `free` (deterministic hash per voice/unison/node) |
| `fm` | Mod | *(off)* | Thru-zero phase modulation index in cycles; pops 1 frame and mono-downmixes it |
| `sync` | Mod | `0` | Nonzero enables hard sync (resets phase, or resets PRNG and color filters for noise waves) |
| `sync.pitch` | Mod (note-aware) | voice `$pitch` | Master sync oscillator pitch (clamped `0..127`); ignored when `sync` is omitted, required post-bus if `sync` is given; mutually exclusive with `sync.freq` |
| `sync.freq` | Mod | *(off)* | Master sync frequency in Hz; the `freq` counterpart to `sync.pitch` |
| `seed` | Scalar int | `0` | Deterministic seed for noise and `phase=free` |
| `amp` | Mod (Amp) | `1` | Linear amplitude multiplier; extends voice lifetime pre-bus; not hoisted on inline first stage |

`freq=` is especially handy for drums, bells, and post-bus tones where Hz is
more natural than MIDI note numbers:

```text
kick:
osc wave=sine freq=54+~k.pit*120
gain level=$amp*~k.amp
```

#### `lfo` — Stateful modulatable-rate LFO
*Stack:* `( -- sig )`. Bipolar output in `[-1.0, 1.0]`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `shape` | Scalar | `sine` | `sine`, `tri`, `saw`, `square`, `rand.step`, `rand.smooth` |
| `rate` | Mod | `1` | Frequency in Hz, clamped `>= 0` (can be modulated at audio rate) |
| `phase` | Scalar | `0` | Initial cycle offset wrapped `[0, 1)`, or literal `free` |
| `seed` | Scalar int | `0` | Deterministic seed for random shapes and `phase=free` |

### Filters and Timbral Shaping

#### `filter` — ZDF TPT state-variable filter
*Stack:* `( a -- out )`. Cytomic/TPT zero-delay-feedback topology with smooth saturation.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `type` | Scalar | `lp24` | `lp12`, `lp24`, `hp12`, `hp24`, `bp12`, `bp24`, `notch`, `ap12` |
| `freq` | Mod | `2000` | Cutoff in Hz, clamped `[min(20, 0.45*sr), 0.45*sr]` |
| `q` | Mod | `0.7071` (`1/√2`) | Resonance, clamped `[0.5, 20]` (24 dB types cascade two stages at `√q`) |
| `drive` | Mod | `0` | Saturation amount `[0, 1]` (between stages on 24 dB types, post-stage on 12 dB) |
| `track` | Mod | *(off)* | Pre-bus only; key tracking around C4 (`cutoff * 2^((pitch - 60)/12 * track)`) |

#### `eq` — Parametric / shelf biquad + tilt tone
*Stack:* `( a -- out )`. One-band RBJ biquad followed by a 1 kHz cut-only tilt filter.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `type` | Scalar | `peak` | `peak`, `lowshelf`, `highshelf` |
| `freq` | Mod | `1000` | Center/shelf frequency in Hz, clamped `[min(20, 0.45*sr), 0.45*sr]` |
| `gain` | Mod | `1` (`0db`) | Linear band gain, clamped `[10^(-24/20), 10^(24/20)]`; write e.g. `-3db` |
| `q` | Mod | `1` | Bandwidth/slope Q, clamped `[0.1, 20]` |
| `tone` | Mod | `0` | Tilt in `[-1, 1]` (negative cuts highs, positive cuts lows, `0` is exact bypass) |

#### `formant` — Parallel vowel formant bank
*Stack:* `( a -- out )`. Three parallel ZDF band-pass stages modeling vowels `a e i o u`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `vowel` | Mod | `0` (`a`) | Literal `a`/`e`/`i`/`o`/`u` (mapping to `0..4`), or any continuous expression clamped `[0, 4]` |
| `shift` | Mod | `0` | Formant frequency shift in semitones, clamped `[-24, 24]` |
| `q` | Mod | `1` | Q multiplier, clamped `[0.25, 4]` |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |

#### `fold` — Continuous west-coast wavefolder
*Stack:* `( a -- out )`. Triangle wavefolder with symmetry-driven 20 Hz DC blocker.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `drive` | Mod | `1` | Input fold gain (`>= 0`); `drive=1 symmetry=0` is exact identity on `[-1, 1]` |
| `symmetry` | Mod | `0` | DC bias before folding `[-1, 1]` (introduces even harmonics; auto DC-blocked) |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |

#### `distort` — Waveshaper + post low-pass
*Stack:* `( a -- out )`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `type` | Scalar | `soft` | `soft` (`tanh`), `asym` (asymmetric `tanh` with smooth DC block), `hard` (clip) |
| `drive` | Mod | `0` | Saturation drive `[0, 1]` |
| `cutoff` | Mod | `20000` | Post-shaper 1-pole LP cutoff in Hz, clamped `[20, 0.45*sr]` |
| `level` | Mod | `1` | Linear output multiplier (`>= 0`) |

#### `crush` — Decimator and bit quantizer
*Stack:* `( a -- out )`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `rate` | Mod | `sr` | Sample-and-hold update rate in Hz, clamped `[1, sr]` |
| `bits` | Mod | `16` | Quantization bit depth, clamped `[1, 24]` |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |

#### `ringmod` — Sine-carrier ring modulator
*Stack:* `( a -- out )`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `freq` | Mod | `440` | Internal sine carrier frequency in Hz (`>= 0`) |
| `mix` | Mod | `0.5` | Dry/wet blend `[0, 1]` |

#### `comb` — Tuned feedback comb / Karplus-Strong resonator
*Stack:* `( a -- out )`. Cubic-interpolated feedback comb with low-pass damping.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `pitch` / `freq` / `time` | Mod | voice `$pitch` | At most one may be given (`pitch` note-aware `0..127`; `freq` Hz `[min(1,0.45*sr), 0.45*sr]`; `time` Mod-duration, static `(0s, 2s]`). Required after `bus` |
| `feedback` | Mod | `0.5` | **Strict** `[-0.99, 0.99]` (out-of-range aborts render); negative gives hollow odd-harmonic response |
| `damp` | Mod | `0` | High-frequency feedback damping `[0, 1]` |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |
| `max` | Scalar dur | static or `125ms` | Buffer ceiling `[1ms, 2s]`; must be `>=` static delay |

#### `allpass` — Schroeder delay all-pass
*Stack:* `( a -- out )`. Flat magnitude response for `|feedback| < 1`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `time` | Mod-duration | `5ms` | Static `[0.1ms, 2s]`, clamped `[1 sample, max]` at runtime |
| `feedback` | Mod | `0.5` | **Strict** `[-0.95, 0.95]` |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |
| `max` | Scalar dur | static or `100ms` | Buffer ceiling `[0.1ms, 2s]`; must be `>=` static `time` |

#### `dcblock` — High-pass DC offset blocker
*Stack:* `( a -- out )`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `freq` | Scalar Hz | `20` | 1-pole high-pass corner in `[1, 200]` Hz |

### Time, Space, and Stereo

#### `delay` — Tempo stereo / cross / ping-pong delay
*Stack:* `( a -- out )`. Includes a cut-only tilt filter inside the feedback path.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `type` | Scalar | `stereo` | `stereo`, `cross`, or `pingpong` (mono sum bounces L → R → L) |
| `time` | Mod-duration | `0.5b` | Static `[0.1ms, 10s]` (linear read); modulated clamped `[0.1ms, max]` (cubic read) |
| `max` | Scalar dur | `2s` (if mod) | `[0.1ms, 10s]`; must be `>=` static `time` |
| `spread` | Scalar dur | `0s` | `[-5s, 5s]`; positive adds delay to Right, negative adds delay to Left |
| `feedback` | Mod | `0` | **Strict** `[0, 0.99]` |
| `tone` | Mod | `0` | Feedback tilt `[-1, 1]` |
| `mix` | Mod | `0` | Dry/wet blend `[0, 1]` (note: defaults to dry `0`) |

#### `chorus` — Multi-voice stereo chorus / flanger
*Stack:* `( a -- out )`. Additive wet output (`input + level * wet`) with evenly panned voices.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `voices` | Scalar int | `2` | `1..4` modulated delay taps |
| `delay` | Scalar dur | `10ms` | Central delay `[0.1ms, 50ms]` (sub-5ms for flanging) |
| `depth` | Mod | `0` | Modulation depth `[0, 1]` (sweeps delay `±45%`) |
| `rate` | Mod | `0.5` | Sweep LFO rate in Hz (`>= 0`) |
| `feedback` | Mod | `0` | **Strict** `[-0.95, 0.95]` |
| `level` | Mod | `0` | Wet addition gain `[0, 1]` (note: defaults to `0`) |

#### `phaser` — Quadrature stereo all-pass phaser
*Stack:* `( a -- out )`. Right channel LFO leads Left by 90° (`+0.25` cycle).

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `stages` | Scalar int | `4` | `1`, `2`, `4`, or `6` cascaded 1st-order all-pass stages |
| `depth` | Mod | `0.5` | Sweep depth `[0, 1]` |
| `rate` | Mod | `0.5` | Sweep rate in Hz (`>= 0`) |
| `feedback` | Mod | `0` | **Strict** `[-0.95, 0.95]` |
| `mix` | Mod | `0.5` | Dry/wet blend `[0, 1]` |
| `freq.min` | Scalar Hz | `200` | Lower sweep bound `[20, 0.45*sr]` |
| `freq.max` | Scalar Hz | `4000` | Upper sweep bound `[freq.min, 0.45*sr]` |

#### `reverb` — Algorithmic stereo reverb
*Stack:* `( a -- out )`. Two selectable topologies:

- `type=fdn` (default) — pre-delay + 4-stage input diffusion + 8-line
  modulated Hadamard feedback delay network.
- `type=dattorro` — Jon Dattorro's 1997 figure-eight plate/hall: shared
  pre-delay, a bandwidth low-pass, four input allpass diffusers, and a
  cross-coupled stereo tank.

Both topologies are **unity-calibrated**: at `mix=1`, `level=1` the wet return
has roughly the same RMS as a dry stereo signal, so a reverb no longer hides a
level jump when it is blended in.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `type` | Scalar | `fdn` | `fdn` or `dattorro` |
| `decay` | Mod-duration | `2s` | RT60 decay time, clamped `[50ms, 30s]`; both topologies track it |
| `size` | Scalar | `1` | Room scale `[0.25, 2]` (scales tank delay lengths) |
| `predelay` | Scalar dur | `0s` | Pre-delay `[0s, 500ms]` |
| `damp` | Mod | `0.4` | High-frequency tank damping `[0, 1]` |
| `mod` | Mod | `0.2` | Tank LFO modulation depth `[0, 1]` |
| `width` | Mod | `1` | Wet return stereo width `[0, 1]` |
| `mix` | Mod | `0.3` | Dry/wet blend `[0, 1]` |
| `level` | Mod | `1` | Post-reverb output gain (`>= 0`), applied to both dry and wet |

```text
@hall: tail=4s
reverb type=dattorro decay=4.5s size=1.8 predelay=35ms damp=0.45 mix=0.85 level=0.9
```

#### `diffuse` — Four-stage stereo all-pass diffuser
*Stack:* `( a -- out )`. Smears transients into lush stereo clouds.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `size` | Scalar | `1` | Delay-time scale `[0.1, 2]` |
| `decay` | Mod | `0.6` | **Strict** `[-0.85, 0.85]` |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |

#### `pan` — Stereo balance panner
*Stack:* `( a -- out )`. Unity-preserving balance law (`pos=0` is `[1, 1]`, never exceeds unity).

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `pos` | Mod | `0` | Stereo position `[-1, 1]` (`-1` full left, `+1` full right) |

#### `width` — Mid/side stereo width + bass mono
*Stack:* `( a -- out )`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `amount` | Mod | `1` | Side gain `[0, 2]` (`0` = mono, `1` = original, `2` = double side) |
| `bass.mono` | Scalar Hz | `0` | Crossover `[0, 500]` Hz below which stereo collapses to mono (`0` disables) |

#### `haas` — Stereo micro-delay widener
*Stack:* `( a -- out )`. Cubic-interpolated single-tap delay, click-free when swept across zero.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `time` | Mod-duration | `10ms` | Clamped `[-30ms, 30ms]`; positive delays Right, negative delays Left, `0` is identity |
| `mix` | Mod | `1` | Dry/wet blend `[0, 1]` |

#### `lr.split` / `lr.merge` and `ms.split` / `ms.merge`
*Stack:* `( stereo -- L R )` / `( L R -- stereo )` and `( stereo -- M S )` / `( M S -- stereo )`. No parameters.

### Dynamics

#### `compress` — Stereo-linked peak compressor
*Stack:* `( a -- out )`. Soft-knee peak compressor with parallel mix, detector HPF, and optional external sidechain.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `threshold` | Mod | `0.2512` (`-12db`) | Linear threshold, clamped `[0, 1]`; write e.g. `-18db` |
| `ratio` | Mod | `4` | Compression ratio (`>= 1`) |
| `knee` | Mod | `1` (`0db`) | Linear soft-knee width, clamped `[1, 10^(24/20)]`; write e.g. `6db` (`1` is hard knee) |
| `attack` | Scalar dur | `10ms` | Attack time `>= 0s` |
| `release` | Scalar dur | `100ms` | Release time `>= 0s` |
| `level` | Mod | `1` | **Linear** makeup multiplier (`>= 0`, not dB) |
| `mix` | Mod | `1` | Parallel dry/wet blend `[0, 1]` |
| `sc.hpf` | Scalar Hz | `0` | 1-pole high-pass on detector `[0, 0.45*sr]` Hz |
| `sidechain` | Mod | *(input)* | Optional external detector signal (e.g. a tapped `@kick`) |

#### `gate` — Stereo-linked noise gate / downward expander
*Stack:* `( a -- out )`. Starts closed (`env = 0`) and opens above threshold.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `threshold` | Mod | `0.0316` (`-30db`) | Linear threshold, clamped `[0, 1]`; write e.g. `-40db` |
| `range` | Mod | `0.001` (`-60db`) | Linear attenuation floor, clamped `[0, 1]`; `0` is full silence |
| `ratio` | Mod | `10` | Downward expansion ratio (`>= 1`) |
| `attack` | Scalar dur | `1ms` | Opening time `>= 0s` |
| `hold` | Scalar dur | `20ms` | Hold time before closing `>= 0s` |
| `release` | Scalar dur | `100ms` | Closing time `>= 0s` |
| `sidechain` | Mod | *(input)* | Optional external key signal |

#### `limit` — Lookahead brickwall peak limiter
*Stack:* `( a -- out )`. Guarantees output never exceeds `ceiling`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `ceiling` | Mod | `0.9886` (`-0.1db`) | Linear output ceiling, clamped `[10^(-60/20), 1]`; write e.g. `-0.3db` |
| `gain` | Mod | `1` (`0db`) | Linear input drive, clamped `[10^(-24/20), 10^(36/20)]` |
| `release` | Scalar dur | `50ms` | Gain recovery time `>= 0s` |
| `lookahead` | Scalar dur | `2ms` | Lookahead window `[0s, 20ms]` (`0s` is zero-latency instant limiting) |

#### `clip` — Zero-latency C1-continuous soft clipper
*Stack:* `( a -- out )`. Exact identity below `ceiling * (1 - knee)` with tanh transition to hard ceiling.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `ceiling` | Mod | `1` (`0db`) | Linear hard ceiling, clamped `[10^(-24/20), 1]`; write e.g. `-0.2db` |
| `drive` | Mod | `1` (`0db`) | Linear input drive, clamped `[10^(-12/20), 10^(24/20)]`; write e.g. `2db` |
| `knee` | Mod | `0.2` | Soft-knee fraction `[0, 1]` (`0` is hard clip) |

#### `transient` — Attack/sustain transient shaper
*Stack:* `( a -- out )`. Three-follower stereo-linked shaper (`±12 dB`; exact identity at `0`/`0`).

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `attack` | Mod | `0` | Onset emphasis `[-1, 1]` |
| `sustain` | Mod | `0` | Tail emphasis `[-1, 1]` |
| `speed` | Scalar | `1` | Detector time-constant scale `[0.25, 4]` |

### Control Voltage and Routing

#### `slew` — Asymmetric lag processor
*Stack:* `( a -- out )`. Exact identity at `rise=0s fall=0s`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `rise` | Scalar dur | `0s` | Rising time constant `>= 0s` |
| `fall` | Scalar dur | `rise` | Falling time constant `>= 0s` |

#### `sh` — Triggered sample-and-hold
*Stack:* `( in trig -- out )`. Latches stereo `in` on rising edge of mono-downmixed `trig` across `threshold`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `threshold` | Mod | `0` | Rising-edge crossing threshold |

#### `follow` — Stereo-linked peak envelope follower
*Stack:* `( a -- out )`. Outputs unipolar `[env, env]`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `attack` | Scalar dur | `5ms` | Rising time constant `>= 0s` |
| `release` | Scalar dur | `100ms` | Falling time constant `>= 0s` |

#### `send` — Post-bus / bus-strip auxiliary send
*Stack:* `( a -- a )`. Post-bus and `@bus:` only; passes the frame through unchanged while accumulating a scaled copy into `@NAME`.

| Param | Kind | Default | Domain / Notes |
|---|---|---|---|
| `to` | Scalar `@NAME` | *(required)* | Target bus name |
| `level` | Mod | `1` | Modulatable linear send level |

---

## Chapter 9. Score-Level Buses, Mixing, and Sidechaining

A command's internal `bus` lives only for that one command within a single
pattern. When you want a shared reverb hall, a drum submix, a mastering strip,
or a kick ducking a bass across the entire piece, you reach for **score-level
mix buses**.

### Defining Mix Strips (`@NAME:`)

A top-level `@NAME:` block defines a persistent stereo mix strip that spans the
entire selected render:

```text
@drums: tail=2s >>@submix
compress threshold=-14db ratio=3 attack=5ms release=80ms level=1.2
eq type=highshelf freq=8000 gain=2db

@verb: tail=6s
reverb decay=2.4s damp=0.35 mix=1 | gain level=0.45

@master:
width amount=1.05 bass.mono=120
limit ceiling=-0.3db release=40ms
```

Rules for `@NAME:` definitions:

- The header accepts an optional `tail=DURATION` (default `10s`, using the
  unified duration grammar, non-negative) and an optional exclusive output
  route `>>@TARGET` (default `@master`).
- `@master` is the final mix strip and cannot route to another bus.
- A bus may be defined **at most once** in a score, must appear before a
  pattern or after a blank line, and marks the score as having begun music (so
  `sr`/`ch`/`bits` must precede it).
- Its body is a post-bus stack program: it starts at stack depth `1` (the sum
  of all audio routed or sent to it), must leave depth `1`, and accepts `|`
  piping, `~lfo`, `~ramp`, stateful `lfo`, `slew`, `sh`, `follow`, `send`,
  taps, feedback, signal pushes, `@other` reads, and helper sub-blocks.
  Voice-only syntax (`bus`, `&slots`, `~env`/`~adsr`/`~slide`, `$pitch`,
  `$amp`, `filter track=`) is rejected.
- Effects on a `@NAME:` strip run continuously from sample 0 across all pattern
  boundaries, so reverb and delay tails glide effortlessly from section to
  section before trimming at the quiet window (capped by `tail=`). A bus stays
  active at least as long as both its feeders and any bus it reads via
  `@other`; an unreferenced bus with no active audio produces nothing.

### Routing and Sends

Commands connect to buses with trailing routing tokens:

- **`>>@bus`** sets the command's exclusive primary destination (at most one
  per command; default is `@master`).
- **`>@bus`** or **`>@bus*EXPR`** sends a parallel copy to `@bus` at unity gain
  (`1.0`) or at the finite scalar gain `EXPR` (evaluated in the command's
  scope). A command may send to multiple distinct buses, but sending twice to
  the same bus on one command is an error.

```text
: kick  pitch=&k amp=0.5 >>@drums >@sc
: lead  degree=&m amp=0.2 >@verb*0.35 >@dub*0.25
: snare pitch=&s amp=0.3 >>@drums >@verb*0.2
```

Inside a post-bus section or `@bus:` strip, `send to=@bus level=EXPR` taps the
stack at that exact point in the chain—letting you send a *post-filter* or
*LFO-modulated* copy to another bus.

### Reading Buses and Silent Sidechain Buses

Any instrument block (pre-bus or post-bus) or `@bus:` strip may include a
standalone **`@NAME`** line (optionally with `>tap` or `>>tap`) to push that
bus's stereo audio at the current score sample onto the stack. Reading
`@master` is a compile error.

- If **`@NAME:` is defined**, readers receive its *post-processed* output.
- If **`@NAME:` is not defined**, it acts as a **silent sidechain bus**: its
  raw feeder sum is available to readers, and it is never mixed into `@master`.

```text
@bass:
@kick >>sc
compress threshold=-20db ratio=6 attack=2ms release=120ms sidechain=$sc
gain level=0.6

: osc pitch=C2 amp=0.5 >>@kick
: osc pitch=C3 amp=0.4 >>@bass
```

**Typo protection.** Sending to a bus that is neither defined nor read
anywhere, or reading a bus that is neither defined nor sent to anywhere, fails
with `undefined bus '@...'`. Sends and reads are tracked across selection
markers so auditioning a slice with `/` still validates sidechain pairs
cleanly.

### Acyclic Scheduling and Parallel Synthesis

All commands and buses form a directed dependency graph. `lnc` topologically
sorts the graph into waves and rejects cycles (`cyclic bus routing involving
'@...'`). Independent patterns (in the non-bus fast path) and independent nodes
within each topological wave (in the bus path) are synthesized in parallel
across available CPU threads.

---

## Chapter 10. Rendering, Listening, and Watch Mode

Once every voice, post-bus chain, and score-level mix strip has summed into
`@master`, `lnc` performs one strict final check before touching your speakers
or disk.

### Headroom and Channel Layout

Every stereo sample in the final mix must be finite and lie within
**`[-1.0, 1.0]`**. linenoise **never clips or normalizes silently**: if even a
single sample exceeds unity, compilation fails with the sample index and peak
value, and neither playback nor a WAV file is produced. Use `gain`, `clip`, or
`limit` on `@master:` when you want controlled loudness.

The engine always renders true stereo internally:

- **`ch=2` (default)** writes interleaved stereo `[L0, R0, L1, R1, ...]`,
  preserving pan, unison spread, Haas widening, and stereo effects.
- **`ch=1`** downmixes each frame via `0.5 * (L + R)`.

### WAV Output (`-o`)

With `-o OUTPUTFILE`, validated float samples are converted to signed 16-bit
PCM (`-1.0` → `-32768`, `0.0` → `0`, `+1.0` → `32767`), written to a sibling
temporary file, finalized, and atomically renamed to `OUTPUTFILE`. If anything
fails before rename, the temporary file is removed and any pre-existing
destination remains untouched.

### Direct Playback (Default)

Without `-o`, `lnc` streams the validated mix straight to your system's default
audio output device via CPAL:

- **Exact match required.** The device must advertise an output configuration
  whose channel count and sample rate exactly match the score's `ch` and `sr`.
  `lnc` never resamples, never converts channels, and never silently falls back
  to writing a WAV.
- **Native sample format.** Playback chooses the best native format offered by
  the device in preference order `f32` → `i16` → `u16` (for `u16`, `-1.0` → `0`,
  `0.0` → `32768`, `+1.0` → `65535`). The score's `bits` setting affects only
  WAV output.
- **Clean drain.** `lnc` blocks until every sample has been submitted and one
  additional silent callback buffer has been produced (with a safety deadline
  of expected playback duration plus 5 seconds), then exits.

### Watch Mode (`-w` / `--watch`)

For iterative composing, keep `lnc song.ln -w` running in a terminal beside
your editor:

- **Waits for your first save.** Watch mode requires the input file to exist at
  startup (so typos fail immediately), then waits quietly without playing until
  you save a change.
- **Immediate silence on edit.** The instant the watched file changes while
  audio is playing, playback stops immediately—before recompilation begins.
  That abrupt quiet is your instant cue that `lnc` saw the save.
- **250 ms debounce.** Recompilation waits until the file has been quiet for
  250 ms, coalescing multi-step editor saves and rapid bursts into one
  recompile of the latest contents.
- **Non-fatal errors and removal.** Syntax errors, clipping, missing audio
  configs, or temporary file removal are printed to stderr (`lnc: path:line:
  message`) and leave playback stopped without exiting. Save a valid version
  (or recreate the file) and playback resumes automatically.
- **Scoped to the resolved file.** Edits to other files in the same directory
  are ignored, while direct writes, atomic rename-over-target saves, and
  delete/recreate cycles on the watched file are all detected.
- **Clean exit.** Press `Ctrl-C` to stop playback, close the watcher, and exit
  with status `0`. When stderr is a terminal, a `Rendering` bar is replaced in
  place by the `Playing` bar and cleared before any diagnostic is printed.
