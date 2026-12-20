# linenoise

`lnc` is a small command-line score compiler. It reads a textual music score
(`.ln`) and either plays it through the system's default audio output device or
writes it to a WAV file:

```sh
lnc input.ln                     # play through the default output device
lnc input.ln -w                  # play after every change to the file
lnc input.ln -o output.wav       # write a WAV file
lnc -o output.wav input.ln       # the option may come first
```

WAV output is opt-in. When `-o OUTPUTFILE` is given, `OUTPUTFILE` is used
exactly as supplied (no extension is derived or appended) and nothing is played.
The file is written atomically: the score is compiled and the complete mix is
validated before the destination is touched, so a failed compile never leaves a
partial or replaced WAV.

Watch mode is playback-only and mutually exclusive with `-o`. It compiles and
plays the score after every file change. See [Watch mode](#watch-mode).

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
selection still establish the `bpm`, `step`, `scale`, `root`, `mode`, variable,
and slot values that the selected commands see, and declarations inside the selected
interval apply to later selected patterns. Only the selected patterns are
rendered, and they begin at time zero on a fresh logical timeline, so discarded
pre-selection duration leaves no leading silence and is never synthesized. An
empty interval such as `/` followed by `.`, or a selection with no commands,
produces a valid empty render. `-o` writes only the selected render and the
default playback path plays only the selected render.

```text
bpm=120 step=1b

# Discarded lead-in.
&0: 0123
: sine degree=&0 amp=0.2

/
# Selected: auditioned from a fresh timeline.
&1: 4567
: sine degree=&1 amp=0.2

# Everything after this point is ignored.
.
&2: 7654
: sine degree=&2 amp=0.2
```

### Global settings and variables

Settings, user variables, and slot definitions are score-global and persist
across patterns. They are whitespace-separated `NAME=VALUE` assignments on
their own line, and several assignments may share one line:

```text
bpm=120 step=1b sr=48000 ch=2 bits=16
tempo=90 root=C4
```

Assignments are processed left to right; a later binding of the same name
replaces an earlier one. Names are non-empty, case-sensitive identifiers over
`[A-Za-z0-9_]+`; there is no length limit. Values are whitespace-free
expressions. `bpm`, `step`, `sr`, `ch`, `bits`, `scale`, `root`, `mode`,
`pitch`, `degree`, `transpose`, `amp`, `dur`, and `tie` are builtin names with
the defaults below. Any other name is a user variable that stores its
unevaluated source text and is recalled with `$NAME` (see
[Variables and scopes](#variables-and-scopes)).

| Name | Type | Scope | Default |
|---|---|---|---|
| `bpm` | number | global or local | `120` |
| `step` | duration (`b`/`s`) | global or local | `1b` |
| `sr` | integer | global only | `48000` |
| `ch` | integer | global only | `2` |
| `bits` | integer | global only | `16` |
| `scale` | scale | global or local | `major` |
| `root` | pitch | global or local | `C4` |
| `mode` | integer | global or local | `0` |
| `pitch` | pitch | command only | unbound (`A4`) |
| `degree` | integer | command only | unbound |
| `transpose` | number | global or local | `0` |
| `amp` | number | global or local | `1` |
| `dur` | duration (`b`/`s`) | global or local | the per-note `step` |
| `tie` | base-36 truth | command only | `0` |

- `bpm` is the tempo used to interpret beat durations. It may be changed
  between patterns and affects only later patterns.
- `step` is the absolute duration from one note onset to the next, written as a
  typed duration expression. A duration literal carries a `b` (beats, using the
  current BPM) or `s` (seconds) suffix; `step` may be a slot-backed sequence so
  each note has its own interval. It may be changed between patterns and
  affects only later patterns.
- `scale` selects the scale used by `degree` pitches (see below). It may be
  changed between patterns and affects only later patterns.
- `root` is the absolute MIDI pitch of scale degree `0`. It accepts the same
  case-insensitive note-base spelling as a pitch base (`C4`, `C#4`, `Db3`,
  `C-4`, or an unsigned MIDI number such as `60`) and may be changed between
  patterns. It is
  not range-clamped; only the final computed pitch is.
- `mode` is a finite integer that rotates the scale's step pattern (see
  below). Expressions such as `mode=1+1` are accepted; fractional, non-finite,
  or out-of-exact-range results are errors. It may be changed between patterns
  and affects only later patterns.
- `sr`, `ch`, and `bits` are output settings. Each may be declared at most once
  and only before the first slot definition or command. `ch` is `1` (mono) or
  `2` (stereo, the mono mix duplicated). Only `bits=16` is supported.
- `pitch`, `degree`, and `tie` may be set only on a command, never globally;
  `sr`, `ch`, and `bits` may be set only globally, never on a command.

A setting, variable, or slot definition may appear before the first pattern or
after a blank line that has committed a pattern. Encountering one inside an
open pattern (after a command with no intervening blank line) is an error;
insert a blank line before it. `sr`, `ch`, and `bits` additionally may not
follow the first slot definition or command.

Values are interpreted when they are needed, not when they are assigned, so a
variable may refer to a name that is defined later. Numeric values accept
decimal integers, decimal floats, and rationals such as `1/4`, with
parentheses, unary signs, and `+ - * /`.

Durations are typed. A duration literal is a number with a `b` or `s` suffix
(`0.25s`, `1b`). Duration arithmetic allows duration `*` number and number `*`
duration (a duration), duration `/` number (a duration), and duration `+` or
`-` duration (a duration); duration `*` duration and number `/` duration are
errors. A `step` or `dur` expression that references a slot is evaluated per
note, so `step=$step*&stepsizes` gives each note its own interval. A trailing
backslash continues a logical line onto the next physical line.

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

A slot definition is a `&` sigil, an identifier over `[A-Za-z0-9_]+`, and a
colon:

```text
&0: 01234567
&123c: abc
&melody: 0123|
```

A `~` sigil introduces a [time-varying source](#time-varying-sources) instead.
A bare `NAME:` definition is reserved for future instrument/effect blocks and
is a syntax error; write `&NAME:` for a slot or `~NAME:` for a source. Slot
definitions are global only. A definition may be
redefined between patterns and later definitions affect only later patterns.
Slot values remain sequences of lowercase base-36 characters (`0-9`, `a-z`)
plus `.` and a trailing `|`, exactly as before: a value is consumed one
character per step, it cycles by default, and a trailing `|` means "stop here",
after which the final value is held. The `|` marker is not itself a value. A `.`
is a rest for `pitch`, `degree`, and `transpose`, a zero amplitude for `amp`,
and an error for `dur`, `step`, and `tie`.

A slot is recalled with `&NAME`:

```text
: sine pitch=C4+&0
:123 sine pitch=C4+&c
```

A settings line whose *value* contains a colon, such as `seg=0.1s:lin`, still
parses as a setting because the `=` precedes the `:`.

On a command line the effective name is the command prefix followed by the
reference, so `&c` on a command prefixed `123` reads slot `123c`. A prefixed
reference uses only the concatenated name; it never falls back to the
unprefixed one, and an undefined exact name is an error.

Variables and slots are separate namespaces: a variable `x` and a slot `x` may
coexist, `$x` refers to the variable and `&x` to the slot. Slot references may
appear in ordinary expressions and arithmetic, so `amp=&levels/2`,
`degree=&melody+$offset`, and `dur=1b*&durations/16` are all valid. Arithmetic on
sequences is element-wise using the usual cycling and holding rules, scalars
broadcast across sequence elements, and a rest propagates through arithmetic.

### Variables and scopes

A `$NAME` reference expands the stored source text of the variable `NAME`
through the current scope chain, recursively and without adding parentheses, so
operator precedence follows the expanded text. Expansion happens only when the
value is needed, so `x=$missing` is harmless until `$x` is consumed. Names are
case-sensitive identifiers with no length limit.

Every command invocation gets a fresh local scope chained to the current global
scope. All `NAME=VALUE` bindings on a command are installed left to right as
local variables, including helpers the generator does not read directly, and
they disappear after the command. Each binding captures the scope visible
immediately before it is installed, so a local override sees the value it
shadows rather than itself, while later bindings can refer to earlier helpers:

```text
amp=0.8
: sine amp=$amp/2 base=C4 offset=7 pitch=$base+$offset
```

Duplicate names in one command, unresolved references, and circular references
are errors. They are reported when the containing value is consumed, with an
evaluation backtrace naming the traversed assignment and reference lines.

A local binding may override a global value for that command only, including
`bpm`, `step`, `scale`, `root`, `mode`, `transpose`, `amp`, and `dur`. Builtin
values are type-checked where they are used; meaningful conversions such as an
integer to a number, an exact number to an integer, and string parsing into the
expected type are allowed. An unbound builtin name expands to its declared
default, so `step=$step/2` sees the inherited `step`. Unknown variables are
string-valued until consumed.

### Commands

Commands have the form `:[PREFIX] COMMAND [NAME=VALUE ...]`. A command without a
prefix is written with whitespace immediately after the colon; a prefix is
adjacent to the colon and separated from the command name by whitespace:

```text
: sine pitch=C4+&0
:123 sine pitch=C4+&c
:A_ sine pitch=&melody
```

The prefix is an arbitrary identifier over `[A-Za-z0-9_]+`. It may not be glued
to the command name, so `:A_ sine` is valid but `:A_sine` is not, and `:sine`
is no longer an unprefixed command (write `: sine`). The prefix affects slot
lookup only; `$NAME` variables are never prefixed. The initial version provides
one command:

```text
: sine pitch=C4+&0 amp=1
```

Every `NAME=VALUE` token on a command is a local binding. The generator reads
the builtin parameters it supports and leaves any other helper bindings
available through the command scope, so `bogus=1` is accepted as an unused
helper while a duplicate name is an error.

- `pitch` (optional, default `A4`) is a [signal expression](#signal-expressions)
  evaluated directly as a MIDI note value. A note literal (`C4`, `C#4`, `Db3`,
  or the alias `C-4`) is recognized anywhere in the expression and folds to its
  MIDI value (`C4` is `60`), a bare number is a MIDI value (`60`, `60.5`), and
  `&slot`, `~source`, `+ - * /`, parentheses, and unary signs combine them. A
  standalone `.` is a rest. There is no implicit `+A4` offset: `pitch=&0`
  evaluates `&0` directly, so `pitch=A4+&0` is the way to add the concert pitch.
  `pitch` and `degree` are mutually exclusive; setting both on one command is an
  error.
- `degree` (optional, alternative to `pitch`) selects a scale degree. It is a
  numeric expression or a base-36 sequence evaluated per step, and must produce
  a finite integer within `[-(2^53-1), 2^53-1]`; fractional results are errors.
  A `.` is a rest, and a slot reference that resolves to a rest propagates it.
  For degree `d` and a scale of `n` offsets, `d = 0` is the `root`, `d = n` is
  one octave above it, and negative degrees wrap downwards (Euclidean
  division). The result is configured by `scale`, `root`, and `mode`; explicit
  `pitch` is unaffected by `mode`.
- `transpose` (optional, default `0`) is a signal expression: a numeric
  semitone offset, possibly fractional and possibly modulated by a source,
  added to the selected pitch (explicit `pitch`, `degree`, or the implicit
  `A4`). A `.` or a slot that resolves to a rest makes the step a rest. It
  participates in command-length calculation like any other sequence, so
  `degree=&0 transpose=~env*12` applies an envelope to a scale degree.
- `amp` (optional, default `1.0`) is a signal expression over scalars, base-36
  sequences (`0` is `0.0`, `z` is `1.0`), and sources. Expressions with slot
  references are evaluated per step, so `amp=&0/2` halves each step's value and
  `amp=~env*&levels` scales an envelope by a per-step level.
- `dur` (optional, default the per-note `step`) is the absolute duration from a
  note's onset to its release trigger, written as a typed duration expression.
  A slot-backed `dur` is evaluated per note; a base-36 sequence maps each digit
  to its numeric value (`0` through `z` map to `0` through `35`), `.` is not a
  valid value, and a trailing `|` holds the final value. A duration sequence is
  scaled with `dur=1b*&d` and divided with `dur=$step/2`. Every resolved
  duration must be finite and strictly greater than zero. `dur` is currently
  accepted only by `sine`.
- `tie` (optional, default `0`) is a per-note base-36 value. Only base-36 `0`
  is false; every other value (including a slot reference) is true, and `.` is
  not a valid value. `tie=0` starts a new voice (except at an untied rest, which
  starts none); a true `tie` continues the voice started by the preceding note.

The computed MIDI value, after transpose, is clamped to `0..127` before
frequency conversion. `root` itself is not independently clamped. A `pitch` or
`transpose` expression with no slots is never a rest, and an `amp` slot's `.`
is `0.0` rather than a rest.

A command has one note per step of its longest slot-backed sequence among
`pitch`, `degree`, `transpose`, `amp`, `step`, `dur`, and `tie`, plus any
sequence referenced inside a signal expression (including a slide target) or by
a scale; this is its *natural* length.
A parameter without slots is a one-step constant, so a command with no slot
references naturally has a single note. The command's logical duration is the
sum of its per-note `step` intervals, independent of `dur`: `dur` only controls
when a note releases, so a note whose `dur` exceeds its `step` keeps sounding
into the following notes. Note boundaries are cumulative: note `i` starts at
`round((step_0 + ... + step_(i-1)) * sr)` samples, so fractional steps do not
accumulate per-note rounding drift. A step is strictly positive in logical time
but may still span zero samples after rounding; such a note consumes its
sequence position and logical time without emitting samples.

Every command in a pattern starts at that pattern's beginning and sums into the
pattern's mix. The pattern's logical duration is the maximum command logical
duration. **Commands shorter than the pattern are extended to fill it:** their
sequences cycle from the start until they reach the pattern's logical end, so a
short line repeats under a longer one instead of dropping out. Filling stops at
the logical end and never continues merely to cover a release tail. The rendered
score mixes each pattern into the output at the cumulative logical time of all
preceding patterns, measured as `round(score_time_seconds * sr)`, so fractional
pattern durations do not accumulate rounding drift and a release tail can
overlap the next pattern.

Each untied, non-rest note creates an independent **voice** whose sine phase
starts at zero. Voices may overlap after later notes begin. A tied note updates
the active voice's scalar controls at its onset without restarting its phase or
its envelope. A tie group releases at the onset of its final note plus that
note's `dur`; earlier tied-note durations are ignored. A tied first note, or a
tied note immediately after an untied rest, is an error. An untied rest creates
no voice and does not stop any voice that is already sounding.

A step is a rest when `pitch`, `degree`, or `transpose` is `.`, or when any
`&slot` referenced anywhere in that parameter resolves to `.` on that step.
(`amp` never rests: a `.` in an `amp` slot is `0.0`.) On a tied rest each
parameter holds independently: slots and slide targets belonging to a resting
parameter skip the step and keep their preceding values, while an `adsr`
envelope in that parameter keeps running and the other parameters still update.

### Signal expressions

`pitch`, `transpose`, and `amp` accept a *signal expression*. After textual
`$NAME` expansion, an expression is built from numbers, note literals (in
`pitch` only), slot references (`&name`), and sources (`~name`), combined with
the usual arithmetic:

```text
pitch=C4+~env*12          # a note literal, an envelope, and a scalar
amp=(1-~e1)*0.5           # parentheses and unary signs
amp=0.1+~e1*0.4
transpose=~env*12
pitch=~glide<(C4+&0)+~env # a slide target plus an envelope
```

Precedence is the ordinary `+ - * /` precedence with unary signs, and `~`
sources are only meaningful in the three modulatable parameters. Using a `~`
reference in any other parameter, inside a slide target, or inside a source
constructor argument is a compile error. A note literal is only recognized in
`pitch` (and `root`); a letter in an `amp` or `transpose` expression is a
syntax error. A slot inside a signal expression is interpreted by the
consuming parameter's type (see [Slots](#slots)).

Each `~slide` node is an independent slide within the voice, so
`pitch=~s1<&a+~s2<&b` runs two slides and sums their interpolated values.

### Time-varying sources

A time-varying source is declared with a `~` sigil, a name, and a colon, and is
recalled with `~NAME`:

```text
~env: adsr attack=0.01s:lin decay=0.1s:exp sustain=0.7 release=0.2s:exp
~glide: slide dur=0.1s:lin
```

The first whitespace-separated token of the body must be a recognized
constructor (`adsr` or `slide`); an empty body or an unknown constructor is a
error at parse time. Sources share a namespace distinct from variables (`$`)
and slots (`&`), so a source, a slot, and a variable may all be named `env`. A
source declaration is resolved in the current command scope when the command is
prepared, and each voice instantiates independent source state, so one envelope
definition can drive many voices without sharing phase or lifecycle.

`adsr` requires all four of `attack`, `decay`, `sustain`, and `release`.
`attack`, `decay`, and `release` are duration expressions, each with an optional
`:CURVE` suffix defaulting to `lin`; `sustain` is a finite level. The shape is
`0 -> 1` during attack, `1 -> sustain` during decay, sustain until the gate
closes at the voice's final `dur`, and `sustain -> 0` during release. If the
gate closes during attack or decay, release begins immediately from the current
value. The `exp` curve is the endpoint-safe ease-out
`(1 - e^(-5t)) / (1 - e^(-5))`.

`slide` requires `dur` (a duration with an optional curve). A slide is applied
as a value modifier in the consuming parameter's type:

```text
pitch=~glide<C4      # arrive at C4 exactly at the tied onset
pitch=~glide>C4      # leave C4 after the tied onset
amp=~glide>0.5
pitch=~glide<(C4+&0) # a compound target needs parentheses
C4+~glide<&0         # or add the note outside the slide
```

`~s<target` is an arriving slide: on a tied note it begins before the note's
onset and reaches the target exactly at that onset. `~s>target` is a departing
slide: it begins at the tied onset and reaches the target after the configured
duration. On the first note of a voice, and on any untied note, the slide
resolves directly to its target with no interpolation. A tied rest holds the
preceding target. An arriving slide must fit between the preceding onset and
the current one; a departing slide must finish before the next onset, or before
the voice's release trigger on the final note.

A slide binds tightly to its target: `slide_op` is a `primary`, so
`~glide<C4+&0` is `(~glide<C4) + &0`, `~glide<1/2` is `(~glide<1) / 2`, and a
compound target must be parenthesized (`~glide<(C4+&0)`). A slide target is a
scalar expression in the consuming parameter's type; it may reference slots but
may not contain `~` sources. An `adsr` source used with `<` or `>`, or a
`slide` source used without one, is a compile error.

A source participates in the surrounding arithmetic, so `amp=~env*$modamount`
scales an envelope and `amp=~e1+~e2` sums two of them. The voice's lifetime is
`gate + max(release)` over every `adsr` referenced anywhere in `amp` (or just
`gate` when `amp` has no envelope); envelopes in `pitch` or `transpose` do not
extend it on their own but keep evaluating whenever `amp` extends the voice.

Division by zero and non-finite results are compile errors. Pure scalar/slot
subexpressions (including slide targets) are checked when the command is
materialized, so `1/0` fails even on a rest or zero-sample step; every division
is also checked at each rendered sample, so `amp=0.5/~env` fails if `~env`
reaches zero.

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

`lnc input.ln -w` (equivalently `--watch`, before or after the input) waits for
a change before compiling and playing the resolved score, then keeps watching
that file. Watch mode is playback-only and cannot be combined with `-o`; the
input must exist at startup, but it may be removed and recreated later.

- **Immediate stop.** When playback is active, a relevant file change stops it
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

&0: 01234567
: sine pitch=C4+&0
```

Eight half-second steps (four seconds) at 48 kHz, 16-bit stereo: a rising
major-scale figure from C4. Run `lnc examples/first.ln -o examples/first.wav`
to write it out.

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

`examples/durations.ln` demonstrates absolute note durations: a duration
sequence that shapes how long each note rings, and a long pedal voice that
overlaps a faster line.

`examples/variables.ln` demonstrates user variables, dynamic global lookup,
command-local helper bindings, and element-wise sequence arithmetic.

`examples/voices.ln` demonstrates independent voices and ties: an untied note
starts a fresh phase-zero voice while a tied note updates the active voice, and
the command is split across physical lines with trailing backslashes.

`examples/modulation.ln` demonstrates time-varying sources inside general
signal expressions: a compound `~glide<(C4+&notes)` pitch target, an independent
`~glide<&shift` transpose, and an `adsr` envelope scaled by a scalar.

`examples/multiline.ln` demonstrates backslash line continuation in a long
command.
