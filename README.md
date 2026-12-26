# Linenoise

Linenoise is a small text-based music language and synthesizer. Write a score in a
plain-text `.ln` file, then use `lnc` to play it, render it to a WAV file, or
replay it whenever you save.

A score can contain notes, rhythms, chords, synthesizer patches, modulation,
effects, and a complete stereo mix. There is no project file or graphical editor
to keep in sync: the text is the music.

## What you can do

- Compose concurrent patterns with notes, rests, ties, chords, scales, and modes.
- Use compact base-36 sequences or readable array sequences for pitches,
  amplitudes, durations, and modulation values.
- Build sounds inline or define reusable instrument and pattern blocks.
- Shape sound with envelopes, slides, LFOs, ramps, audio-rate modulation, taps,
  feedback, and stateful control-voltage processors.
- Create polyphonic unison, stereo effects, score-level mix buses, sends, and
  sidechains.
- Play directly through the default audio device, render 16-bit PCM WAV files,
  or work interactively with watch mode.
- Get deterministic output, line-aware diagnostics, progress indicators, and
  safe atomic WAV writes.

## Quick start

You need a recent Rust toolchain and a working audio output device for direct
playback. Build the command-line program with Cargo:

```sh
cargo build --release
```

Then render an example:

```sh
./target/release/lnc examples/midnight_jazz.ln -o /tmp/linenoise.wav
```

Or play it directly:

```sh
./target/release/lnc examples/midnight_jazz.ln
```

The executable is `target/release/lnc`. `make release` is equivalent to
`cargo build --release`; `make build` builds the debug version.

### Examples

The `examples/` directory contains small language demonstrations as well as
complete tracks. Good starting points are:

| Example | Shows |
| --- | --- |
| [`inline.ln`](examples/inline.ln) | Inline pipelines, blocks, chords, and routing |
| [`blocks.ln`](examples/blocks.ln) | Reusable instruments, stack operations, and effects |
| [`modular.ln`](examples/modular.ln) | Taps, feedback, stateful LFOs, CV, and sidechaining |
| [`dynamics.ln`](examples/dynamics.ln) | Compression, gating, clipping, limiting, and mastering |
| [`durations.ln`](examples/durations.ln) | Typed duration expressions |
| [`scales.ln`](examples/scales.ln) | Scales, modes, roots, and degree notation |
| [`selection.ln`](examples/selection.ln) | Auditioning part of a score |
| [`voices.ln`](examples/voices.ln) | Ties, rests, and overlapping voices |

Several longer examples have companion notes, including
[`rendezvous.md`](examples/rendezvous.md), [`black_baby.md`](examples/black_baby.md),
and [`the_orange_theme.md`](examples/the_orange_theme.md).

## Command-line usage

```text
lnc [-o OUTPUTFILE] <input>
lnc [-w|--watch] <input>
```

Examples:

```sh
lnc song.ln                 # render and play once
lnc song.ln -o song.wav     # render to exactly this path
lnc -o song.wav song.ln     # options may appear in either order
lnc song.ln --watch         # replay after each saved change
```

### Playback and WAV output

- With no `-o`, `lnc` plays the validated render through the system's default
  output device.
- With `-o PATH`, `lnc` writes a 16-bit PCM WAV file to **exactly** `PATH`.
  It does not add or replace an extension, and it does not play the result.
- WAV output is written through a temporary sibling file and renamed only after
  compilation, validation, and writing succeed. A failed render does not replace
  an existing file.
- `-w` and `--watch` are aliases and cannot be combined with `-o`.
- An input path is tried as written first. If it does not exist and has no
  extension, `lnc` also tries the same path with `.ln` appended.
- Errors are written to stderr as `lnc: path:line: message` when a source line is
  known. Invalid command-line options include a usage summary.

Playback requires an output configuration whose sample rate and channel count
match the score exactly. Linenoise does not resample or silently fall back to a
WAV file. The score's `bits` setting affects WAV output, not the native playback
format.

When stderr is connected to a terminal, `lnc` displays `Rendering` and `Playing`
progress bars. Redirected or piped stderr stays quiet. Pressing `Ctrl-C` cancels
rendering or playback cleanly and exits successfully without leaving a partial
WAV file.

### Watch mode

Watch mode waits for the first save instead of playing immediately. Each change
stops current playback, waits for the file to be quiet for 250 ms, and then
renders the newest contents. Errors are reported without terminating the watcher;
save a valid score to resume playback. Direct writes, atomic editor saves, and
delete-and-recreate cycles for the watched file are supported. `Ctrl-C` closes
the watcher and stops playback.

## A first score

A score is made from settings, reusable definitions, and command lines. Consecutive
commands form one pattern and play together; a blank line starts the next pattern.

```text
sr=48000 ch=2 bpm=112 step=1/2b

~pluck: env attack=8ms decay=420ms:exp
&melody: 0 4 7 11 7 4

: osc pitch=C4+&melody amp=~pluck*0.25 dur=0.45b
```

The main pieces are:

- `bpm`, `step`, `sr`, `ch`, and other `name=value` settings configure a score.
- `&melody:` declares a reusable sequence slot.
- `~pluck:` declares a time-varying signal.
- `: ...` starts a command. Here it uses an oscillator whose pitch follows the
  sequence and whose amplitude follows the envelope.

Comments start with `#`. A physical line ending in an unescaped `\` continues
onto the next line. Assignments do not allow spaces around `=`.

## Patterns and structure

### Concurrent patterns

Every command line between blank lines belongs to the same pattern. Commands in
a pattern start at the same time and are mixed together. Patterns play in source
order, one after another. Declarations may appear between patterns, but not in
the middle of an open pattern.

A pattern's length is based on note onsets (`step`), not on release tails. Shorter
commands repeat or hold their sequences to fill the pattern. Envelopes, delays,
and reverbs may ring over the boundary into the next pattern.

The final line of a pattern may repeat it:

```text
: kick pitch=&drum amp=0.4
: bass degree=&bass amp=0.25
repeat 4
```

`repeat N` accepts an integer from 1 through 10,000 and must be the last line of
the pattern. `N` may be a variable expression.

### Reusable pattern blocks

A `%name:` block groups command lines for reuse:

```text
# Assume `kick`, `hat`, `&kick`, and `&hat` are defined above.
%drums:
: kick pitch=A1+&kick amp=0.45
: hat  pitch=C4+&hat amp=0.12

: %drums
: %drums amp=0.8
```

Pattern blocks may call other pattern blocks and accept local overrides. They
are expanded at the point where they are called; defining one does not produce
a sound by itself.

### Selection markers

A line containing only `/` starts (or advances) an audition selection. A line
containing only `.` ends the score. The compiler synthesizes from the last
`/` up to the first `.`. Without `/`, it starts at the beginning of the file.
Without `.`, it continues to the end. The selection starts at time zero and
includes the release and effect tails of the selected notes.

The compiler still parses and validates the lead-in so settings, slots, and
definitions remain available. It ignores everything after the first `.`.

```text
# setup and an unselected section
&melody: 0 2 4 7

/
: osc pitch=C4+&melody amp=0.2
.
# unfinished experiments below the dot are ignored
```

## Notes, rhythm, and harmony

### Pitch and degrees

Commands can set a raw MIDI `pitch`, a scale `degree`, or a `transpose` in
semitones. `pitch` defaults to A4 (MIDI 69) when no pitch or degree is supplied.
Note names are case-insensitive: `C4`, `C-4`, `60`, `C#4`, and `Db4` are valid
forms where appropriate.

`scale` defaults to `major`, `root` defaults to `C4`, and `mode` defaults to 0.
Built-in scales include:

```text
major minor harmonic-minor melodic-minor
major-pentatonic minor-pentatonic blues chromatic whole-tone diminished
ionian dorian phrygian lydian mixolydian aeolian locrian phrygian-dominant
```

Aliases such as `M`, `m`, `Mp`, `mp`, `hm`, `mm`, `b`, `c`, `wt`, and `dim` are
also available. A custom scale is a compact ascending offset string such as
`02479` or `0`. `mode` rotates a scale's intervals while keeping degree 0 on the
root. Fractional degrees interpolate between adjacent scale notes.

```text
scale=dorian root=D4
: osc degree=0 amp=0.2
: osc degree=2.5 amp=0.15
```

### Chords

Comma-separated pitches or degrees create independent voices on one step. Named
pitch chords cover common triads and extensions:

```text
: osc pitch=C3,Eb3,G3 amp=0.12
: pad pitch=D3:m9 amp=0.1
: pad degree=0,2,4,6 root=C4 amp=0.1
```

Chord arithmetic and slides broadcast lane by lane. A tied chord must keep the
same number of lanes so that each voice has an unambiguous continuation.

### Steps, durations, ties, and rests

Linenoise uses typed durations:

- `b` means beats, converted using the effective `bpm`;
- `s` means seconds;
- `ms` means milliseconds.

The same duration grammar is used by `step`, `dur`, envelopes, LFO periods,
bus tails, and DSP parameters. Fractions such as `1/8b`, expressions such as
`(1+2)/4b`, and arithmetic such as `1b+250ms` are supported. Duration arithmetic
is checked: adding a number to a duration or multiplying two durations is an
error.

`step` controls the time between note onsets. `dur` controls how long a note's
gate stays open and can be longer than `step`, allowing overlapping voices.

```text
: osc pitch=C4,E4,G4 step=1/2b dur=1b amp=0.12
```

A `tie` continues the current voice without restarting its oscillator or
envelopes. A `.` is a rest in `pitch`, `degree`, or `transpose`; an untied rest
leaves existing voices alone, while a tied rest holds the current voice. A slot
sustain (`-`) repeats the previous value, and in pitch or degree slots it also
acts as an automatic tie.

### Decibels

Any numeric literal can use a case-insensitive `db` suffix. It is converted to a
linear value with `10^(dB/20)`:

```text
amp=-6db
compress threshold=-18db knee=6db
limit ceiling=-0.3db gain=3db
```

The suffix works in scalar expressions, slots, signal expressions, and timed
expressions. Numeric DSP parameters use linear values; `db` is the readable way
to specify a decibel amount. Note names such as `Db4` are not affected.

## Slots and variables

### Sequence slots

A compact slot uses base-36 digits (`0`–`9`, `a`–`z`), rests (`.`), sustains
(`-`), and optional visual barlines (`|`):

```text
&melody: 0 4 7 b | 7 4 0 .
&velocity: 8c zc 8c zc
```

Slots are interpreted according to where they are used. In pitch-like
parameters, digits are semitone/degree values. In amplitude parameters, compact
digits map from 0 to 1. In `step`, `dur`, and ordinary DSP parameters they are
numeric values.

Array slots use full tokens and are useful for note names, chords, durations,
and exact amplitudes:

```text
&notes: [C3 . E3,G3 -]
&amps:  [0.2 0.35 0.15 0.3]
&times: [1/2b 1/4b 1/4b]
```

A trailing `||` makes a slot hold its last value instead of cycling. Arithmetic
on slots is element-wise; scalar values broadcast across a slot. Slots can be
redefined between patterns, and later definitions affect later patterns.

A command may have a prefix immediately after its colon:

```text
&lead.notes: 0247
:lead_ osc degree=&notes
```

Then `&notes` resolves as `&lead_notes` (the prefix is concatenated exactly).
Prefixes affect slots only, not variables or signals.

### Variables and scopes

`name=value` bindings are textual and lazy: a variable can refer to a value that
is assigned later, as long as it exists when the expression is used. Variables,
slots, signals, pattern blocks, and buses have separate namespaces.

Use `$name` or `${name}` to reference a variable. Braced defaults are evaluated
only when needed:

```text
amp=0.25
: osc pitch=${note=C4} amp=${level=$amp}
```

Commands have local scopes. Assignments on a command are installed from left to
right and can provide helpers to later parameters. Undefined variables,
duplicate parameters, and circular references produce diagnostics with an
evaluation backtrace.

## Modulation and signals

A signal is declared with `~name:` and can be used in a modulatable expression:

```text
~pluck: env attack=5ms decay=250ms:exp
~vibrato: lfo shape=sine rate=5hz sync=key
~open: ramp dur=2b from=300 to=6000

: osc pitch=C4+~vibrato*0.2 amp=~pluck*0.3
: filter freq=~open
```

Signals are instantiated independently for each voice where appropriate, so
polyphonic envelopes do not share state.

- **`env` / `adsr`** provide attack, hold, decay, sustain, and release envelopes.
  Curves can be `lin`, `exp`, `in`, or `s`.
- **`slide`** moves between tied-note targets. Use `~name<target` for an arriving
  slide or `~name>target` for a departing slide.
- **`lfo`** provides sine, triangle, saw, pulse (with `square` as an alias),
  `rand.step`, or `rand.smooth` modulation. It can use `rate` or a typed
  `period`, a `phase`, a `pw` pulse width, a `seed`, and `sync=key`, `sync=free`,
  or `sync=pattern`.
- **`ramp`** moves once from `from` to `to` over `dur`, then holds its final value.

Signals can be combined with `+`, `-`, `*`, `/`, and parentheses. Division by
zero and non-finite results are errors. Envelopes used in an amplitude path keep
a voice alive for their release or one-shot tail; LFOs and ramps do not extend a
voice on their own.

### Shared periodic waveforms

The periodic shapes `sine`, `tri`, `saw`, and `pulse` are shared vocabulary:
the `osc` oscillator and the `lfo` modulation source both understand them, with
`square` accepted everywhere as an alias of `pulse`. Where a shape takes a pulse
width (`pw`, default `0.5`) the value is clamped to `0.01..=0.99` and ignored by
non-pulse shapes. The two words differ in domain, not in shape: `osc` renders
band-limited audio-rate waveforms with pitch, detune, FM, hard sync, and
amplitude controls, while `lfo` evaluates the ideal control-rate shape with a
rate/period and `sync` control. `osc` also keeps its noise colors (`noise`,
`pink`, `brown`) and `lfo` its random shapes (`rand.step`, `rand.smooth`); those
are not part of the shared periodic set. Named signal-declaration LFOs use a
static `pw`; the stateful DSP `lfo` block accepts a modulatable pulse width.

By default `osc` band-limits `saw`, `tri`, and `pulse` to suppress aliasing.
Pass `bandlimit=polyblep` explicitly for the same behavior, or
`bandlimit=none` to render the raw, uncorrected waveform while keeping every
other oscillator control. The setting is accepted and ignored by waveforms it
cannot affect, such as `sine` and the noise colors.

## Instruments and pipelines

Every command runs a stereo processing program built from stack-based words. Start with a single inline word:

```text
: osc wave=saw pitch=C3 amp=0.2
```

Pipe stages with `|`:

```text
: osc wave=saw pitch=C3 | filter type=lp24 freq=900 q=1.2 | gain
```

A leading assignment segment supplies command-level values without being
mistaken for DSP parameters:

```text
: amp=0.2 cutoff=900 | osc wave=saw pitch=$pitch | filter freq=$cutoff | gain
```

Named instrument blocks are reusable stack programs. A block ends at a blank
line:

```text
bass:
osc wave=saw pitch=$pitch
filter type=lp24 freq=${cutoff=500} q=1.4
gain level=$amp

: bass pitch=E2 amp=0.3 cutoff=700
```

Blocks may contain helper assignments, call other blocks, and use `$pitch` and
`$amp` for the command's voice tracks. A block must leave one stereo frame on
the stack. `sine` is not a built-in command, but it is a valid name for a user
block.

The stack words are `dup`, `drop`, `swap`, `over`, `rot`, `add`, `sub`, `mul`,
`mix`, and `gain`. Stereo can be split and rebuilt with `lr.split`, `lr.merge`,
`ms.split`, and `ms.merge`.

### Taps, feedback, and audio-rate control

Append `>name` to peek at a frame while leaving it on the stack, or `>>name` to
pop it. Refer to a tap as `$name` in later modulatable parameters. A standalone
`<name` reads the previous sample of a tap, enabling feedback and resonant loops.

```text
osc wave=saw pitch=$pitch >raw
filter freq=5000+$raw*1800
```

Standalone `$...` and `~...` lines push signals onto the stack. The stateful DSP
words `lfo`, `slew`, `sh`, and `follow` provide audio-rate control: the block
`lfo` can have a modulated rate, `slew` smooths changes, `sh` is a triggered
sample-and-hold, and `follow` tracks a stereo-linked peak envelope.

### Per-command buses and unison

The `bus` word separates a block into a per-voice section and a post-voice
section. It can create up to 16 scaled unison voices with `unison`, `detune`,
`spread`, `phase`, and octave or semitone `transpose`. Post-bus effects run on
the summed command and can ring out for the configured `tail` duration.

```text
synth:
osc wave=saw pitch=$pitch
filter type=lp24 freq=1200 q=1.2
gain level=$amp
bus unison=3 detune=0.12 spread=0.8 tail=1s
chorus voices=2 delay=12ms depth=0.25 level=0.2

: synth pitch=C3 amp=0.2
```

## Score-level mixing and sidechains

Score-level buses are declared with `@name:`. They process audio across pattern
boundaries and are useful for shared reverb, submixes, sends, and mastering.
`@master` is the final output bus.

```text
# Assume `kick` and `pad` instrument blocks are defined above.
@drums: tail=0.5s
compress threshold=-12db ratio=3

@verb: tail=3s
reverb type=dattorro decay=2s mix=1 | gain level=0.35

@master:
limit ceiling=-0.3db

: kick >>@drums
: pad >@verb*0.4
```

Routing uses:

- `>>@bus` for one exclusive destination;
- `>@bus` or `>@bus*EXPR` for parallel sends;
- `send to=@bus level=EXPR` inside a post-bus or score-bus block;
- a standalone `@bus` line to read a bus for processing or sidechaining.

Undefined buses can be used as silent sidechain buses. Linenoise validates the
routing graph, rejects cycles, and renders independent graph branches in
parallel.

## DSP catalogue

All DSP words process stereo frames. Parameters marked as modulatable accept
signal expressions; scalar parameters are fixed when the block is compiled.
Values are validated or smoothly clamped to their safe range, while stability-
critical feedback limits remain strict.

### Generators and modulation

- `osc`: `sine`, `tri`, `saw`, `pulse`, `noise`, `pink`, or `brown` oscillator
  with `bandlimit=polyblep|none` (default `polyblep` for the discontinuous
  shapes); supports MIDI `pitch`, Hz `freq`, PWM, detune, FM, hard sync,
  oscillator sync, phase, seed, and amplitude.
- `lfo`: stateful sine, triangle, saw, pulse (`square` alias), `rand.step`, or
  `rand.smooth` LFO with a modulatable rate and pulse width.
- `sh`, `slew`, and `follow`: sample-and-hold, asymmetric smoothing, and envelope
  following.

### Filters and tone

- `filter`: `lp12`, `lp24`, `hp12`, `hp24`, `bp12`, `bp24`, `notch`, and `ap12`
  state-variable filters with resonance, drive, and key tracking.
- `eq`: parametric peak, low-shelf, or high-shelf EQ with a tilt control.
- `formant`: vowel formant bank with vowel morphing, shift, Q, and mix.
- `fold`, `distort`, `crush`, `ringmod`, and `dcblock` for waveshaping,
  quantization, ring modulation, and DC removal.

### Delay, space, and stereo

- `delay`: stereo, cross, or ping-pong delay with feedback, tone, spread, and
  tempo-aware or modulated time.
- `comb`, `allpass`, `haas`, and `diffuse`: resonators, all-pass networks,
  stereo micro-delay, and transient diffusion.
- `chorus`, `phaser`, `reverb`, `pan`, and `width`: modulation, reverb (including
  `fdn` and `dattorro` topologies), panning, and mid/side width processing.
- `lr.split`, `lr.merge`, `ms.split`, and `ms.merge`: channel and mid/side stack
  routing.

### Dynamics and routing

- `compress`: stereo-linked compressor with soft knee, parallel mix, detector
  high-pass filtering, and an external sidechain.
- `gate`: noise gate/downward expander with hold, release, and sidechain.
- `limit`, `clip`, and `transient`: lookahead limiting, soft clipping, and
  attack/sustain shaping.
- `send`: post-bus auxiliary send.

## Output details and safety

Linenoise renders internally as stereo and supports `ch=2` (default) or `ch=1`
(mono downmix). `sr` sets the sample rate and `bits=16` is the supported WAV
bit depth. `sr`, `ch`, and `bits` are global output settings and must be set
before musical definitions.

Before playback or file output, the complete mix is checked for finite samples
within `[-1, 1]`. Linenoise never clips or normalizes silently. Use `gain`,
`clip`, or `limit` when you want controlled level. Release tails, delay echoes,
and reverb tails are retained until they become quiet or reach their configured
ceiling.

WAV conversion uses signed 16-bit PCM (`-1` maps to `-32768`, `+1` maps to
`32767`).

## Emacs mode

The `emacs/` directory contains `linenoise.el`, a self-contained major mode
named `linenoise-mode` for editing `.ln` score files. It uses only Emacs's
built-in facilities and provides grammar-based syntax highlighting: it
classifies words by their syntactic position rather than from a fixed list of
names, so user-defined blocks and DSP words are highlighted alike. It follows
unescaped backslash continuations as one logical line, recognizes `#` comments
only at the start of a physical line, and does not compile or play scores.

Add the directory to `load-path` and require the feature:

```elisp
(add-to-list 'load-path "/path/to/linenoise/emacs")
(require 'linenoise)
```

Opening any `.ln` file then selects `linenoise-mode` automatically through
`auto-mode-alist`. The ERT test suite runs in batch mode without the Rust
toolchain or an audio device:

```sh
emacs -Q --batch -L emacs -l emacs/linenoise-test.el \
      -f ert-run-tests-batch-and-exit
```

## Using the Rust library

The crate also exposes the renderer:

```rust
use linenoise::render;

let rendered = render(source)?;
println!("{} Hz, {} channels", rendered.sample_rate, rendered.channels);
// rendered.samples contains interleaved f64 samples in [-1.0, 1.0].
```

`linenoise::render_with_progress` adds cooperative progress reporting and
cancellation for embedding applications.
