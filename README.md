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
: osc degree=&0 amp=0.2

/
# Selected: auditioned from a fresh timeline.
&1: 4567
: osc degree=&1 amp=0.2

# Everything after this point is ignored.
.
&2: 7654
: osc degree=&2 amp=0.2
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
replaces an earlier one. Names are non-empty, case-sensitive **dotted
identifiers**: one or more `[A-Za-z0-9_]+` segments joined by single `.`
characters (`o2.wave`, `sync.pitch`, `mel.ody`). Leading, trailing, and doubled
dots are rejected, and `-` stays the subtraction operator, so `$pitch-12` is
`($pitch) - 12` rather than a name. There is no length limit. Values are
whitespace-free expressions. `bpm`, `step`, `sr`, `ch`, `bits`, `scale`, `root`, `mode`,
`pitch`, `degree`, `transpose`, `amp`, `dur`, and `tie` are builtin names with
the defaults below. Any other name is a user variable that stores its
unevaluated source text and is recalled with `$NAME` (see
[Variables and scopes](#variables-and-scopes)).

| Name | Type | Scope | Default |
|---|---|---|---|
| `bpm` | number | global or local | `120` |
| `step` | duration (`b`/`s`/`ms`) | global or local | `1b` |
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
| `dur` | duration (`b`/`s`/`ms`) | global or local | the per-note `step` |
| `tie` | base-36 truth | command only | `0` |

- `bpm` is the tempo used to interpret beat durations. It may be changed
  between patterns and affects only later patterns.
- `step` is the absolute duration from one note onset to the next, written as a
  typed duration expression. A duration literal carries a `b` (beats, using the
  current BPM), `s` (seconds), or `ms` (milliseconds) suffix; `step` may be a
  slot-backed sequence so each note has its own interval. It may be changed
  between patterns and affects only later patterns.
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

A `~` sigil introduces a [time-varying signal](#time-varying-signals) instead,
and a bare `NAME:` line with an empty remainder introduces an
[instrument block](#instrument-blocks); a bare `NAME: VALUE` definition is a
syntax error. Write `&NAME:` for a slot or `~NAME:` for a signal. Slot
definitions are global only. A definition may be
redefined between patterns and later definitions affect only later patterns.
Slot values remain sequences of lowercase base-36 characters (`0-9`, `a-z`)
plus `.` and a trailing `|`, exactly as before: a value is consumed one
character per step, it cycles by default, and a trailing `|` means "stop here",
after which the final value is held. The `|` marker is not itself a value; on a
block or command line `|` separates pipe stages instead (see
[Inline commands and pipes](#inline-commands-and-pipes)). A `.`
is a rest for `pitch`, `degree`, and `transpose`, a zero amplitude for `amp`,
and an error for `dur`, `step`, and `tie`.

A slot is recalled with `&NAME`:

```text
: osc pitch=C4+&0
:123 osc pitch=C4+&c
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
: base=C4 offset=7 pitch=$base+$offset amp=$amp/2 | osc | gain
```

Duplicate names in one command, unresolved references, and circular references
are errors. They are reported when the containing value is consumed, with an
evaluation backtrace naming the traversed assignment and reference lines.

Two braced forms delimit the name and add a lazy default: `${name}` is
identical to `$name`, while `${name=default}` expands `name` when it is bound in
the scope chain (or has a builtin default) and otherwise expands `default` in
the current scope. The default is evaluated only when it is needed, so a
reference inside it that is shadowed by a bound `name` is harmless. Braces
nest, so `${a=${b=1}}` works. Empty names (`${}`), empty defaults (`${a=}`), and
an unclosed `${` are compile errors. Because `NAME=VALUE` splits at the first
`=`, `wave=${o2.wave=saw}` is parameter `wave` with value `${o2.wave=saw}`.

A local binding may override a global value for that command only, including
`bpm`, `step`, `scale`, `root`, `mode`, `transpose`, `amp`, and `dur`. Builtin
values are type-checked where they are used; meaningful conversions such as an
integer to a number, an exact number to an integer, and string parsing into the
expected type are allowed. An unbound builtin name expands to its declared
default, so `step=$step/2` sees the inherited `step`. Unknown variables are
string-valued until consumed.

### Commands

Commands have the form `:[PREFIX] COMMAND [NAME=VALUE ...]`, optionally joined
with `|` pipe separators. A command without a prefix is written with whitespace
immediately after the colon; a prefix is adjacent to the colon and separated
from the command name by whitespace:

```text
: osc pitch=C4+&0
:123 osc pitch=C4+&c
:A_ osc pitch=&melody
: lead degree=&0 amp=0.2
```

The prefix is an arbitrary identifier over `[A-Za-z0-9_]+`. It may not be glued
to the command name, so `:A_ osc` is valid but `:A_osc` is not, and `:osc` is
not an unprefixed command (write `: osc`). The prefix affects slot lookup only;
`$NAME` variables are never prefixed.

A command line invokes one of three things:

- a **named block** (`: lead ...`), resolved to the current `lead:` definition
  (see [Invoking a block](#invoking-a-block)). `sine` is not a built-in
  command: `: sine` reports `unknown command 'sine'` unless a user-defined
  `sine:` block exists;
- a **single-stage inline stack block** whose first word is a reserved DSP/stack
  word or starts with `$`, `~`, `<`, or `@`;
- an **inline `|`-piped chain** that mixes the above.

Every `NAME=VALUE` token on a named command is a local binding. The builtin
parameters it supports are read from that scope and any other names remain
available as helpers through the command scope, so `bogus=1` is accepted as an
unused helper while a duplicate name is an error.

#### Inline commands and pipes

An inline command compiles to an anonymous stack block and renders through the
same instrument pipeline as a named block. The simplest form is a single stage
such as `: osc pitch=C4 amp=0.3` or `: osc wave=saw amp=&vel >>@synth`. Adding
`|` joins stages, and any stage may be a DSP word, a signal push (`$...`,
`~...`), a feedback push (`<name`), or a bus read (`@name`):

```text
: osc wave=saw degree=&m | filter freq=800 | gain >>@verb
: degree=&m amp=&vel | osc wave=saw | fold drive=3 | gain
: osc pitch=C4 amp=0.3 | bus unison=2 spread=0.6 | delay time=1/8b mix=0.3 | gain
```

On the **first stage**, `NAME=VALUE` parameters naming a builtin variable
(`bpm`, `step`, `scale`, `root`, `mode`, `pitch`, `degree`, `transpose`, `amp`,
`dur`, `tie`) are hoisted into the command scope; everything else stays on the
word. `osc` is special: its `amp=` always stays on `osc`. This makes
`: osc wave=saw pitch=C4+&0 amp=&vel` set the command pitch (including rests,
ties, and slides) while `amp=&vel` scales the oscillator. Parameters on a
**named block** first stage are all hoisted, so `: lead degree=&m amp=0.3
cutoff=800 | filter freq=$cutoff` installs `degree`, `amp`, and `cutoff` in the
command scope before the block runs.

A piped command may instead begin with an **assignment segment**. Every token
in the assignment segment must be `NAME=VALUE` (with an identifier `NAME` and
non-empty `VALUE`):

```text
: cutoff=900 amp=~env*0.4 degree=&m | osc wave=saw | filter freq=$cutoff | gain
```

The assignment segment installs command-local bindings first; the remaining
segments are plain block lines, so stage 1 of such a command does **not** hoist
(DSP words keep all of their own parameters). On `: pitch=C4 | osc wave=saw
pitch=$pitch+12 | gain`, `pitch=C4` sets the command pitch while `osc`'s
`pitch=$pitch+12` stays on `osc` rather than overwriting the command pitch.

Command-level bus routing (`>>@bus`, `>@bus`, `>@bus*EXPR`) must be trailing: it
is accepted only after the final stage, e.g. `: osc | gain >>@verb >@dub*0.3`.
A trailing tap on the final stage (`: osc | gain >x >>@verb`) stays on the
stage. Routing anywhere else, or in the middle of a chain, is a compile error
(`bus routing must appear at the end of an inline command`), as are empty pipe
segments (`| osc`, `osc |`, or `osc | | filter`). A single-stage command must
start with a reserved word or one of the `$ ~ < @` sigils; other text without a
pipe (`: pitch=C4`, `: -bad`) is still reported as `invalid command name '...'`.

- `pitch` (optional, default `A4`) is a [signal expression](#signal-expressions)
  evaluated directly as a MIDI note value. A note literal (`C4`, `C#4`, `Db3`,
  or the alias `C-4`) is recognized anywhere in the expression and folds to its
  MIDI value (`C4` is `60`), a bare number is a MIDI value (`60`, `60.5`), and
  `&slot`, `~signal`, `+ - * /`, parentheses, and unary signs combine them. A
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
  semitone offset, possibly fractional and possibly modulated by a signal,
  added to the selected pitch (explicit `pitch`, `degree`, or the implicit
  `A4`). A `.` or a slot that resolves to a rest makes the step a rest. It
  participates in command-length calculation like any other sequence, so
  `degree=&0 transpose=~env*12` applies an envelope to a scale degree.
- `amp` (optional, default `1.0`) is a signal expression over scalars, base-36
  sequences (`0` is `0.0`, `z` is `1.0`), and signals. Expressions with slot
  references are evaluated per step, so `amp=&0/2` halves each step's value and
  `amp=~env*&levels` scales an envelope by a per-step level.
- `dur` (optional, default the per-note `step`) is the absolute duration from a
  note's onset to its release trigger, written as a typed duration expression.
  A slot-backed `dur` is evaluated per note; a base-36 sequence maps each digit
  to its numeric value (`0` through `z` map to `0` through `35`), `.` is not a
  valid value, and a trailing `|` holds the final value. A duration sequence is
  scaled with `dur=1b*&d` and divided with `dur=$step/2`. Every resolved
  duration must be finite and strictly greater than zero.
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

Each untied, non-rest note creates an independent **voice** whose oscillator
phase starts at zero. Voices may overlap after later notes begin. A tied note updates
the active voice's scalar controls at its onset without restarting its phase or
its envelope. A tie group releases at the onset of its final note plus that
note's `dur`; earlier tied-note durations are ignored. A tied first note, or a
tied note immediately after an untied rest, is an error. An untied rest creates
no voice and does not stop any voice that is already sounding.

A step is a rest when `pitch`, `degree`, or `transpose` is `.`, or when any
`&slot` referenced anywhere in that parameter resolves to `.` on that step.
(`amp` never rests: a `.` in an `amp` slot is `0.0`.) On a tied rest each
parameter holds independently: slots and slide targets belonging to a resting
parameter skip the step and keep their preceding values, while an `env`
envelope in that parameter keeps running and the other parameters still update.

### Signal expressions

`pitch`, `transpose`, and `amp` accept a *signal expression*. After textual
`$NAME` expansion, an expression is built from numbers, note literals (in
`pitch` only), slot references (`&name`), and signals (`~name`), combined with
the usual arithmetic:

```text
pitch=C4+~env*12          # a note literal, an envelope, and a scalar
amp=(1-~e1)*0.5           # parentheses and unary signs
amp=0.1+~e1*0.4
transpose=~env*12
pitch=~glide<(C4+&0)+~env # a slide target plus an envelope
```

Precedence is the ordinary `+ - * /` precedence with unary signs, and `~`
signals are only meaningful in the three modulatable parameters. Using a `~`
reference in any other parameter, inside a slide target, or inside a signal
constructor argument is a compile error. A note literal is only recognized in
`pitch` (and `root`); a letter in an `amp` or `transpose` expression is a
syntax error. A slot inside a signal expression is interpreted by the
consuming parameter's type (see [Slots](#slots)).

Each `~slide` node is an independent slide within the voice, so
`pitch=~s1<&a+~s2<&b` runs two slides and sums their interpolated values.

### Time-varying signals

A time-varying signal is declared with a `~` sigil, a name, and a colon, and is
recalled with `~NAME`:

```text
~env: env attack=0.01s:lin decay=0.1s:exp sustain=0.7 release=0.2s:exp
~pluck: env attack=0.01s hold=0.05s decay=0.4s
~glide: slide dur=0.1s:lin
```

The first whitespace-separated token of the body must be a recognized
constructor (`env`, `adsr`, `slide`, or `lfo`); an empty body or an unknown
constructor is an error at parse time. Signals share a namespace distinct from variables (`$`)
and slots (`&`), so a signal, a slot, and a variable may all be named `env`. A
signal declaration is resolved in the current command scope when the command is
prepared, and each voice instantiates independent signal state, so one envelope
definition can drive many voices without sharing phase or lifecycle.

`env` declares an envelope from `attack`, `hold`, `decay`, `sustain`, and
`release`; `adsr` is an exact alias for `env`. `attack`, `decay`, and `release`
are duration expressions, each with an optional `:CURVE` suffix defaulting to
`lin`. `hold` is a plain duration that does not accept a curve suffix, and
`sustain` is a finite level. The parameters may appear in any order, and which
of them are present selects one of three families:

- **One-shot** (`decay`, with optional `attack` and `hold`): runs
  `0 -> 1 -> 1 -> 0` over `attack -> hold -> decay` and ignores the gate. The
  shapes are `D`, `AD`, `HD`, and `AHD`.
- **Gated decay-sustain** (`decay` and `sustain`, with optional `attack`,
  `hold`, and `release`): rises and decays to `sustain`, holds it until the gate
  closes at the voice's final `dur`, then releases `sustain -> 0`. The shapes
  are `DS`, `ADS`, `HDS`, `AHDS`, `DSR`, `ADSR`, `HDSR`, and `AHDSR`. `release`
  defaults to `0s:lin`, which drops straight to zero at the gate.
- **Gated attack-release** (`release` without `decay`): holds `1.0` until the
  gate, then releases. The shapes are `R` and `AR` (with an implicit
  `sustain = 1.0`).

`attack` defaults to `0s:lin` and `hold` defaults to `0s` in every family. An
envelope must belong to one of these families: `hold` or `sustain` without
`decay`, `decay` and `release` without `sustain`, and an `attack` with neither
`decay` nor `release` are compile errors at the declaration. If the gate closes
during attack, hold, or decay, release begins immediately from the current
value (for example `1.0` during hold). The `exp` curve is the endpoint-safe
ease-out `(1 - e^(-5t)) / (1 - e^(-5))`.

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
may not contain `~` signals. An `env` (or `adsr`) signal used with `<` or `>`,
or a `slide` signal used without one, is a compile error.

A signal participates in the surrounding arithmetic, so `amp=~env*$modamount`
scales an envelope and `amp=~e1+~e2` sums two of them. A voice lives for at
least `gate`, extended to the longest active envelope duration over every
envelope referenced in `amp`: `gate + release` for a gated envelope (or just
`gate` when it has no release), and `attack + hold + decay` for a one-shot
envelope, so a one-shot tail may outlive the gate (while a shorter one-shot
still keeps the voice alive until `gate`, outputting `0` once finished). When
`amp` references no envelope the voice lives for `gate`. Envelopes in `pitch`
or `transpose` do not extend it on their own but keep evaluating whenever `amp`
extends the voice.

Division by zero and non-finite results are compile errors. Pure scalar/slot
subexpressions (including slide targets) are checked when the command is
materialized, so `1/0` fails even on a rest or zero-sample step; every division
is also checked at each rendered sample, so `amp=0.5/~env` fails if `~env`
reaches zero.

#### LFOs

An `lfo` signal is a stateless waveform driven by voice or score time. It
requires a `shape` and exactly one of `rate` (in Hz after textual expansion,
with an optional trailing lowercase `hz`) and `period` (a duration):

```text
~lfo1: lfo shape=sine rate=2hz phase=0 sync=key seed=0
~lfo2: lfo shape=rand.smooth period=1/2b sync=free seed=42
~trem: lfo shape=tri rate=6 sync=free
~vib:  lfo shape=sine rate=5.5 sync=key
```

Shapes are `sine`, `tri`, `saw`, `square`, `rand.step`, and `rand.smooth`, all
bipolar in `[-1.0, 1.0]`. `phase` is a cycle offset wrapped into `[0, 1)`,
`seed` is an exact integer, and `sync` is `key` (restart with each voice) or
`free` (run on score time, so it stays continuous across overlapping voices and
sequential selected patterns while resetting at a `/` selection). `rand.step`
and `rand.smooth` derive a deterministic value per integer cycle from
`(seed, cycle)`, so evaluation is reproducible and O(1). Arguments must be
constant scalars/durations: `&` slots and `~` signals are rejected. An LFO does
not extend a voice's lifetime by itself, and using `<` or `>` slide syntax on
an `lfo` signal is a compile error.

### Output

The float mix must stay within `[-1.0, 1.0]` at every sample. If it does not,
compilation fails and neither a WAV nor playback is produced; amplitudes are
never normalized or clipped automatically.

### WAV (`-o`)

Valid samples are converted to signed 16-bit PCM (`-1.0` -> `-32768`,
`+1.0` -> `32767`, `0` -> `0`) and written to the exact path supplied. The
render is true stereo: `ch=1` writes `0.5 * (L + R)` per frame, while `ch=2`
writes interleaved `[L0, R0, L1, R1, ...]` samples, so pan, unison spread, and
post-voice effects are reproduced rather than duplicated mono.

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
# A first score: a shimmering Cmaj9 arpeggio over a warm bass drone.

bpm=112 step=0.5b
~bell: env attack=8ms decay=420ms:exp
~pad:  env attack=60ms decay=250ms:exp sustain=0.65 release=200ms:exp

&arp:  047be747047bge74
&bass: 0...7...9...5...

: osc pitch=C4+&arp  dur=0.45b amp=~bell*0.32
: osc pitch=C3+&bass dur=1.9b  amp=~pad*0.24
```

Sixteen eighth-note steps at 48 kHz, 16-bit stereo: a shimmering Cmaj9 arpeggio
over a warm bass drone. Run `lnc examples/first.ln -o examples/first.wav` to
write it out.

`examples/scales.ln` demonstrates a modal journey across named scales, an alias
(`mp`), a custom scale, numeric and named `root` changes, modes, pitch
spellings (accidentals, `C-4`, MIDI numbers), and fractional `transpose`.

`examples/patterns.ln` demonstrates four sequential patterns separated by blank
lines forming an Am7–Fmaj7–Cmaj7–G6 chord progression with bass, arpeggio, and
melody.

`examples/selection.ln` demonstrates selection markers: a discarded intro and
draft verse, a selected harmonized chorus begun by `/`, and a terminating `.`
that leaves an unfinished sketch unparsed.

`examples/durations.ln` demonstrates absolute note durations and rhythmic
slot-backed `step` sequences: overlapping harp arpeggios, a ringing bass pedal,
and crisp millisecond (`ms`) clave staccato hits.

`examples/variables.ln` demonstrates a theme-and-variations piece built with
dynamic global lookup, command-local helper bindings and shadowing, sequence
arithmetic, holding slots (`|`), slot prefixes (`:v`), local `bpm`, and braced
`${name}` / nested `${a=${b=default}}` defaults.

`examples/voices.ln` demonstrates independent overlapping pizzicato voices
underneath a singing legato cello line using ties and tied rests.

`examples/modulation.ln` demonstrates a portamento ballad using arriving and
departing slides (`<` and `>`), linear and exponential curves, and the
`env`/`adsr` envelope families (one-shot `AHD` with `hold`, gated `AR`, `ADS`,
and `AHDSR`).

`examples/lfos.ln` demonstrates a three-section mono modular-synth etude
covering all six LFO shapes (`sine`, `tri`, `saw`, `square`, `rand.step`,
`rand.smooth`), `rate` and `period` units, `phase`, `seed`, `sync=key` vs
`sync=free`, and explicit mono output settings (`sr`, `ch=1`, `bits`).

`examples/multiline.ln` demonstrates backslash line continuation across
settings, signal declarations, and harmonized commands.

`examples/blocks.ln` demonstrates a three-section electro-funk mini-track built
from composable blocks (voice-only blocks, block-calls-block subroutines, local
helper assignments, stack operations `add`/`sub`/`drop`, `osc phase=free`,
`lp12` pre/post-bus filters, octave unison `transpose`, `ringmod`, `compress`,
`phaser` frequency bounds, `delay type=cross`, and resonant `chorus`).

`examples/inline.ln` demonstrates inline `: lines` (single-stage and piped),
`|`-piped instrument and `@bus:` blocks, a leading `k=v |` assignment segment,
`osc amp=&vel` with `SeqKind::Amp`, bare `gain`, piping a named block into
inline effects, and an inline `| bus |` chain.

## Instrument blocks

A bare `NAME:` line whose remainder is empty defines a reusable **stack
instrument block** (bare `NAME: VALUE` definitions remain an error). A block
has a body of assignment and word-invocation lines, delimited by a blank line,
a selection marker, or end of file:

```text
bass:
osc wave=saw pitch=$pitch detune=4
filter type=lp24 freq=600 q=2 drive=0.2
gain level=$amp
bus unison=2 detune=0.1 spread=0.6
distort type=soft drive=0.3 level=0.9

: bass pitch=C2 amp=0.3
: bass pitch=G2 amp=0.3
```

Rules:

- A block name is a dotted identifier and may not collide with a reserved
  command or DSP word (`bus`, `osc`, `filter`, `gain`, ...). A user block
  may be named `sine`, which is no longer a built-in command.
- After `NAME:`, blank lines and `#` comments are skipped before the first body
  line; the body then runs across consecutive non-blank lines until a blank
  line, a `/` or `.` marker, or end of file. An empty body is an
  `"empty block definition"` error.
- A body line is either one or more `NAME=VALUE` local helper bindings or a
  word line `WORD [NAME=VALUE ...]`. Commands (`:`), slots (`&`), signals
  (`~`), and nested `NAME:` headers are rejected. Duplicate parameters on a
  word line are errors. Any body line may join several stages with `|`, e.g.
  `osc wave=saw pitch=$pitch | filter freq=800 | gain`; a piped line and the
  equivalent multi-line body produce identical audio.
- Block definitions are global, must appear before a pattern or after a blank
  line, mark the score as `seen_music = true` (so `sr`/`ch`/`bits` must precede
  them), and may be redefined between patterns to affect later patterns only.
- Bodies, stack depth, and recursion are validated lazily when a `: BLOCK`
  command is prepared, so helper blocks may forward-reference one another.

### Invoking a block

Any identifier is accepted as a command name at parse time. `: BLOCKNAME ...`
resolves to the current block definition and reports `unknown command '...'`
if there is none, so `: sine` is an unknown command until a `sine:` block is
defined. All standard command builtins (`bpm`, `step`, `scale`, `root`, `mode`,
`pitch`, `degree`, `transpose`, `amp`, `dur`, `tie`) apply, along with
arbitrary caller parameters:

```text
: bass degree=&line amp=0.25 filter.q=3 cutoff=500
```

Caller parameters are installed into the command scope. Inside the block,
`$pitch` and `$amp` resolve to the command's compiled voice pitch
(degree/pitch plus transpose) and amp tracks. They may appear in any pre-`bus`
modulatable expression, including local helpers and sub-block arguments, but
using them in a scalar parameter, a slide target, or any post-`bus` expression
is a compile error. A block applies its own amplitude explicitly with
`gain level=$amp`; the command's `amp` is not multiplied in automatically.

### The stack, `bus`, and unison

The block body is a stack program over stereo signals. Every DSP word has a
fixed stack effect, checked statically when the block is invoked:

| Word | Effect | Word | Effect |
|---|---|---|---|
| `dup` | `( a -- a a )` | `gain` | `( a -- out )`, `level` |
| `drop` | `( a -- )` | `mix` | `( a b -- out )`, `balance` |
| `swap` | `( a b -- b a )` | `add` / `sub` | `( a b -- out )` |
| `over` | `( a b -- a b a )` | `mul` | `( a b -- out )` (ring mod) |
| `rot` | `( a b c -- b c a )` | `osc` | `( -- sig )`, or `( mod -- sig )` with `fm` |

`gain` scales the top frame by a modulatable `level`. An explicit `gain
level=EXPR` reads `&slot` references as amplitudes (`SeqKind::Amp`: `0..z` map
to `0.0..1.0`, `.` is `0.0`), so `gain level=&vel` and `osc amp=&vel` share one
interpretation. A **bare** `gain` (no `level=`) defaults to the command's voice
amp track in a pre-bus section and to unity (`1.0`) after `bus` or inside a
`@bus:` block. It therefore applies the command's `amp=` (global, leading
`amp=... | ...` segment, or `: block amp=...`) exactly once, and an envelope in
that `amp` extends the voice lifetime; it never reads a block-local `amp=`
assignment (use `gain level=$amp` for that) and is never inserted implicitly. With a global
`amp=0.5` and `: osc wave=saw pitch=C4 amp=0.3 | gain`, the oscillator scales by
its explicit `0.3` and the bare `gain` by `$amp` (`0.5`), producing `0.15`;
bind `amp=0.3` in a leading assignment segment instead (`: amp=0.3 | osc ...
| gain`) to scale only at `gain`.

A **voice block** has no `bus`: each untied note runs the whole body and its
output is summed into the pattern. A **bus block** (`bus` must be depth 1, and
at most once) closes the per-voice section, sums all voices (and unison
sub-voices) into a command bus, and opens a post-bus section that must also
leave one signal. `bus` parameters are `unison` (`1..16`, default `1`),
`detune`, `spread` (`-1..1`), `phase`, `transpose`, and `tail` (default `10s`).
Unison spreads sub-voice pitch by `u_k * detune / 2`, pans each sub-voice with a
unity-preserving balance law at `u_k * spread` (where
`u_k = 2k/(N-1) - 1`), offsets `k >= 1` by `transpose`, adds `k * phase / N` to
each oscillator's initial phase, and scales each sub-voice by `1/N`.

After the bus, a delay-bearing chain keeps running until both channels have
been within `[-1e-5, 1e-5]` for `max(100ms, longest chain delay)` consecutive
samples (or the `tail` ceiling is reached), and trailing silence is trimmed, so
a short pluck can ring into a following pattern without being cut off.

### Intra-block taps, signal pushes, and feedback

A trailing `>name` / `>>name` on a block body line captures the top of the
stack into a block-local signal `$name`. `>name` **peeks** (leaves the frame)
and `>>name` **pops** it. The binding takes effect on the following lines only,
so `osc pitch=$pitch >pitch` reads the incoming `$pitch` before rebinding it.
Every tap allocates a fresh write-once slot, so re-tapping a name never
overwrites an earlier value captured by a lazily evaluated variable.

`$name` may be used in any modulatable DSP parameter, where it is the mono
downmix `0.5 * (L + R)` of the tapped stereo frame, enabling audio-rate
modulation without stack juggling. A bare `$name` line pushes the full stereo
frame back onto the stack. A `$...` / `~...` line pushes a tapped signal or a
control-signal expression (`~env`, `~lfo`, `~slide`, arithmetic).

A `<name` line pushes the **previous sample** of tap `name` (silence on sample
0), enabling one-sample feedback for self-FM, filter feedback, and
Karplus-Strong-style loops. A `<name` must have a matching `>name` or `>>name`
in the same block section or sub-block:

```text
pluck:
osc pitch=$pitch >x
<x          # the previous sample of the oscillator
sub         # first difference
slew rise=1ms fall=20ms
gain level=$amp
```

Taps are local to the section that creates them. A pre-bus tap used after
`bus` is a compile error, as is a tap used where a scalar value is required
(`delay spread=$x`, `bus unison=$x`, and so on). The stateful `lfo` block word
plus the `slew`, `sh`, and `follow` CV words are documented in the DSP table
below; `lfo rate` is a full signal expression in Hz, so an envelope or another
LFO can modulate it.

### DSP words

| Word | Parameters (Mod unless noted) | Notes |
|---|---|---|
| `osc` | `wave` (Scalar, default `sine`: `sine`/`tri`/`saw`/`pulse`/`noise`/`pink`/`brown`), `pitch`, `pw`, `detune`, `phase` (Scalar, cycles or `free`), `fm`, `sync`, `sync.pitch`, `seed` (Scalar int), `amp` (Mod, default `1.0`, `SeqKind::Amp` slots, extends voice lifetime) | Split-detuned, thru-zero FM, hard sync, PolyBLEP/PolyBLAMP anti-aliasing, deterministic white/pink/brown noise; an omitted `sync` makes `sync.pitch` unnecessary, so `osc pitch=C4` works after `bus` and inside `@bus:` blocks |
| `filter` | `type` (Scalar: `lp12`/`lp24`/`hp12`/`bp12`/`hp24`/`bp24`/`notch`/`ap12`), `freq`, `q`, `drive`, `track` (pre-bus only) | ZDF TPT state-variable filter with saturation and key tracking |
| `fold` | `drive`, `symmetry`, `mix` | Continuous west-coast triangle wavefolder, DC-free when `symmetry` is nonzero |
| `comb` | at most one of `pitch` (note-aware), `freq`, `time` (Mod duration); `feedback`, `damp`, `mix`, `max` (Scalar duration) | Tuned feedback comb / Karplus-Strong resonator |
| `allpass` | `time` (Mod duration), `feedback`, `mix`, `max` (Scalar duration) | Schroeder delay all-pass, flat magnitude for `|feedback| < 1` |
| `formant` | `vowel` (Mod, or the literal `a`/`e`/`i`/`o`/`u`), `shift`, `q`, `mix` | Three parallel vowel formant band-passes |
| `dcblock` | `freq` (Scalar Hz, default `20`) | 1-pole high-pass DC-offset blocker |
| `distort` | `type` (Scalar: `asym`/`soft`/`hard`), `drive`, `cutoff`, `level` | Waveshaper plus a 1-pole low-pass |
| `crush` | `rate`, `bits`, `mix` | Sample-and-hold decimator and bit quantizer |
| `phaser` | `stages` (Scalar: 1/2/4/6), `depth`, `rate`, `feedback`, `mix`, `freq.min`, `freq.max` (Scalar) | Quadrature stereo all-pass sweep |
| `ringmod` | `freq`, `mix` | Built-in sine carrier |
| `compress` | `threshold`, `ratio`, `knee` (dB), `attack`, `release` (Scalar durations), `level`, `mix`, `sc.hpf` (Scalar Hz), `sidechain` | Stereo-linked peak compressor with soft knee, parallel `mix`, and a high-passed detector; `sidechain` reads a signal instead of the input |
| `eq` | `type` (Scalar: `peak`/`lowshelf`/`highshelf`), `freq`, `gain`, `q`, `tone` | RBJ peaking biquad or Q-parameterized shelf plus a cut-only tilt filter |
| `pan` | `pos` | Unity-preserving balance law |
| `delay` | `type` (Scalar: `stereo`/`cross`/`pingpong`), `time` (Mod duration), `max` (Scalar duration), `spread` (Scalar duration), `feedback`, `tone`, `mix` | Tempo delay; a constant `time` keeps the original linear read, a modulated one sweeps with cubic interpolation |
| `chorus` | `voices` (Scalar: 1..4), `delay` (Scalar duration), `depth`, `rate`, `feedback`, `level` | Multi-voice chorus / flanger |
| `reverb` | `decay` (Mod duration), `size` (Scalar), `predelay` (Scalar duration), `damp`, `mod`, `width`, `mix` | 8-line modulated Hadamard FDN with input diffusion |
| `diffuse` | `size` (Scalar), `decay`, `mix` | Four-stage stereo Schroeder all-pass diffuser |
| `limit` | `ceiling`, `gain`, `release` (Scalar duration), `lookahead` (Scalar duration) | Lookahead brickwall peak limiter (`lookahead=0s` is an instant limiter) |
| `gate` | `threshold`, `range`, `ratio`, `attack`/`hold`/`release` (Scalar durations), `sidechain` | Stereo-linked noise gate / downward expander |
| `transient` | `attack`, `sustain`, `speed` (Scalar) | Attack/sustain transient shaper |
| `clip` | `ceiling`, `drive`, `knee` | Zero-latency C1-continuous soft clipper |
| `width` | `amount`, `bass.mono` (Scalar Hz) | Mid/side width control with bass mono-ing |
| `haas` | `time` (Mod duration), `mix` | Single-tap micro-delay stereo widener |
| `lr.split` / `lr.merge` | — | `( a -- L R )` / `( L R -- a )`: process left and right independently |
| `ms.split` / `ms.merge` | — | `( a -- M S )` / `( M S -- a )`: process mid and side independently |
| `lfo` | `shape` (Scalar: `sine`/`tri`/`saw`/`square`/`rand.step`/`rand.smooth`), `rate` (Hz), `phase` (Scalar cycles or `free`), `seed` (Scalar int) | Stateful per-voice / per-bus LFO; `rate` is a full signal expression |
| `slew` | `rise`, `fall` (Scalar durations; `fall` defaults to `rise`) | Asymmetric lag processor; exact identity at `0s`/`0s` |
| `sh` | `threshold` | Triggered sample-and-hold: `( in trig -- out )`, latches on rising edges |
| `follow` | `attack`, `release` (Scalar durations; defaults `5ms`/`100ms`) | Stereo-linked peak envelope follower, unipolar output |
| `send` | `to` (Scalar `@NAME`), `level` | Post-bus / `@bus:` only: `( a -- a )`, accumulates a scaled copy into a bus |

Scalar parameters are constant (no `~` signals, `&` slots, or `$pitch`/`$amp`)
and reject out-of-domain values; modulatable parameters accept a full signal
expression and clamp smoothly so LFO and envelope modulation never aborts a
render. Stability-critical `feedback` values reject out-of-range modulation:
`delay feedback` must stay in `[0, 0.99]`, `comb feedback` in `[-0.99, 0.99]`,
and `phaser`/`chorus`/`allpass`/`diffuse` feedback or decay in `[-0.95, 0.95]`
(`diffuse` in `[-0.85, 0.85]`).

### Modulated durations

Every duration-valued DSP parameter (`delay time`, `comb time`, `allpass
time`, `reverb decay`, and `haas time`) is a full signal expression that also
accepts duration literals: `10ms`, `0.5s`, `1b`, or the `N/D<unit>` shorthand
`1/8b`, `3/16b`, `1/2s`, `5/2ms`. The unit (`ms`, `s`, or `b` for beats) is
optional, and a bare number is seconds, so `~lfo*0.005` and `$tap*0.01`
compose freely:

```text
delay time=1/8b+~lfo*4ms feedback=0.3 mix=0.4
comb  time=5ms+~env*1ms damp=0.4
haas  time=12ms*~lfo mix=0.5
```

A constant duration parameter keeps the tight, backwards-compatible buffer
sizing and interpolation; a modulated one is sized from `max` (or a safe
default) and read with cubic interpolation for smooth pitch sweeps.

### Stereo stack workflows

`lr.split` and `ms.split` push two mono frames (channel or mid/side) that can
be processed independently before `lr.merge` / `ms.merge` joins them back into
stereo. A split immediately followed by its merge is an exact identity, and
envelopes routed through a split keep propagating voice lifetime:

```text
ms.split
filter type=bp12 freq=1200 q=2   # shapes only the Side
ms.merge
```

`examples/synth1.ln` builds a complete Synth1-style instrument from a reusable
`synth1:` block (dual oscillators, sub-oscillator split-detune, FM, hard sync,
a resonant saturating key-tracked filter, an LFO vibrato and tremolo, unison
with stereo spread, and distortion/EQ/pan/delay/chorus) and plays it across a
multi-pattern, multi-voice score.

## Score-level buses and routing

A top-level `@NAME:` line defines a **score-level mix bus** that spans the whole
score. The body is a post-bus stack program: it starts at depth 1 (the summed
stereo input of everything routed to it), must leave one signal, and may use
`lfo`, `slew`, `sh`, `follow`, `send`, taps, signal pushes, `@other` reads, and
helper sub-blocks. Like instrument blocks, a `@NAME:` body line may join stages
with `|`, e.g. `reverb decay=1.1s mix=0.45 | gain level=0.7`. Voice-only syntax (`bus`, `&slots`, `~env`/`~adsr`/`~slide`,
`$pitch`/`$amp`, `filter track=`) is rejected.

```text
@drums: tail=2s >>@submix
delay time=1/8b feedback=0.3 mix=0.4
eq freq=8000 gain=3
```

The header accepts an optional `tail=DURATION` (default `10s`) and an optional
`>>@TARGET` exclusive output route (default `@master`). `@master` is the final
mix strip and may not route elsewhere. A bus may be defined at most once, and
all defined buses are validated in topological dependency order; bus graphs must
be acyclic.

Commands route with `>>@bus` (exclusive primary destination, default
`@master`) and send parallel copies with `>@bus` or `>@bus*EXPR`:

```text
: kick  pitch=&k amp=0.5 >>@drums
: lead  degree=&m amp=0.2 >@dub*0.35
: snare pitch=&s amp=0.3 >>@drums >@dub*0.25 >@sc
```

Inside a post-bus section or `@bus:` block, `send to=@bus level=EXPR` taps the
stack at that point and accumulates a modulatable scaled copy into another bus.
Delays and chorus tails on a bus persist seamlessly across pattern boundaries
and are trimmed after the quiet window (capped by `tail=`).

### Reading buses and sidechaining

A standalone `@NAME` line (with an optional tap suffix) inside any instrument
block — pre-bus or post-bus — or `@bus:` body pushes that bus's stereo audio at
the current score sample onto the stack. Reading `@master` is a compile error.
When `@NAME:` is defined, readers receive its post-processed output; an
undefined bus is a **silent sidechain bus** whose raw feeder sum is available to
readers but is never mixed into `@master`.

```text
@bass:
@kick >>sc
compress threshold=-20 ratio=6 attack=2ms release=120ms sidechain=$sc
gain level=0.6

: osc pitch=C2 amp=0.5 >>@kick
: osc pitch=C3 amp=0.4 >>@bass
```

Sending to a bus that is neither defined nor read anywhere, or reading a bus
that is neither defined nor sent to anywhere, is reported as `undefined bus`
(a typo guard). A bus that is sent to and read is treated as a silent sidechain
bus and is not added to `@master`.

`examples/modular.ln` demonstrates taps, feedback, the CV words, score-level
buses, `send`, `@master:` processing, and sidechaining. `examples/westcoast.ln`
shows the timbral blocks (`fold`, `comb`, `formant`, `dcblock`, colored noise,
the extended `filter`/`eq` types), `examples/space.ln` the space and stereo
blocks (`reverb`, modulated `delay`, `diffuse`, `allpass`, `width`, `haas`,
`lr.split`/`ms.split`), and `examples/dynamics.ln` the dynamics blocks
(`limit`, `gate`, `transient`, `clip`, and the extended `compress`).
