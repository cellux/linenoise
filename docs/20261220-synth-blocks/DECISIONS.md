# Decisions

This file records the design decisions that shape the implementation of
milestones.

It is deliberately separate from `PHASES.md` (ordered work) and `DIARY.md`
(append-only progress log):

- A **phase** is finished and then never changes.
- A **decision** stays in force and is referenced by several phases until it is
  explicitly superseded.
- `DIARY.md` records *that* a decision was resolved, not the decision itself.

Decisions are never deleted. When a decision changes, mark the old one
`superseded by Dn` and add a new decision entry.

## D1 — Dotted identifiers, one shared incremental scanner

`is_identifier` accepts `segment ('.' segment)*` with non-empty segments, so
`a.b` and `o2.wave` are valid while `.a`, `a.`, `a..b`, and `a-b` are not.
`util::scan_identifier` is the single incremental scanner used by `expr`,
`params::TimedParser`, `signal_expr`, and `eval::expand`; it consumes a `.` only
when the next byte is `[A-Za-z0-9_]`, so `$pitch-12` remains `($pitch) - 12`.
`-` stays strictly the subtraction / unary-negation operator.

## D2 — Braced variable expansion with lazy defaults

`${name}` is identical to `$name`. `${name=default}` looks `name` up in the
current scope chain (or a builtin default): if found it expands `name` and
**never** evaluates `default`; otherwise it expands `default` in the current
scope. Braces nest, so `${a=${b=1}}` works. Empty names, empty defaults, and an
unclosed `${` are compile errors at the referencing line. Because
`NAME=VALUE` tokenization splits at the first `=`, `wave=${o2.wave=saw}`
tokenizes as parameter `wave` with value `${o2.wave=saw}`.

## D3 — `ms` and `hz` as textual modifiers

`Unit::Milliseconds` converts as `amount * 0.001` seconds. `params::parse_hz`
strips one trailing lowercase `hz` and parses the remainder as a slot-free
scalar `Expr` (with the documented fraction fallback for `lfo period`, see D4).
`SeqKind::Numeric` is added for DSP parameters: base-36 digits `0..z` → `0..35`
with `.` rejected and note literals never recognized.

## D4 — LFO time-varying signal

`~name: lfo ...` adds `LfoShape` / `LfoSync` / `LfoRecipe` to `src/signal.rs`
and `"lfo"` to `SIGNAL_CONSTRUCTORS`. The recipe is a stateless function of a
cycle count, so evaluation at any time is O(1). `sync=key` uses voice-elapsed
seconds, `sync=free` uses score-elapsed seconds from the start of the selected
render; `SignalTrack::eval` therefore carries both `elapsed` and
`score_seconds`. `rand.step` / `rand.smooth` are deterministic via
`util::hash_unit_bipolar(seed, cycle)`. LFOs never extend voice lifetime
(`ResolvedSignal::max_release` counts only envelopes).

The plan's `period=1/2b` form is accepted even though the ordinary typed
duration grammar reads it as `1 / (2b)`: `Evaluator::lfo_period_seconds` tries
the typed grammar first and falls back to a `FRACTION UNIT` reading for
`NUM/NUM` followed by `b`, `s`, or `ms`. This fallback is local to `lfo period`;
the typed-duration grammar elsewhere is unchanged.

## D5 — Blocks compile to a positional stack program; DSP algorithms stay pure

A `NAME:` block is compiled once per `: BLOCK` command into a
`BlockTemplate { pre_bus, post_bus, has_bus, unison, tail }`. Each stack word
becomes a `DspNode` whose parameters are positional `ParamRef`s
(`Scalar`/`Int`/`Mod(index)`/`Omitted`); modulatable parameters are collected
into `DspTemplate::mods` as `ResolvedSignal`s and instantiated per voice with
`CommandRecipe::build_track`. `src/dsp/` holds only pure, parameterized
algorithms (`osc`, `filter`, `fx`) and the stereo `Frame` type; the evaluator
owns scope, slot resolution, and the per-sample stack engine. Sub-block calls
are inlined during compilation with a call stack for recursion and a
`call_stack.len() > 1` rule that rejects `bus` in a subroutine.

## D6 — `$pitch`/`$amp` use private sentinels

The block base scope binds `pitch` and `amp` to the internal source strings
`"\u{1}p"` and `"\u{1}a"` (shadowing caller bindings). `signal_expr` parses
those control-prefixed atoms as `RawSignalExpr::VoicePitch`/`VoiceAmp`, which
resolve to `SignalTrack::VoicePitch`/`VoiceAmp` and evaluate against the
current voice's pitch (plus transpose) and amp tracks. They are not spellable
in `.ln` source, and using them in a scalar parameter, a slide target, or any
post-bus expression is a compile error.

## D7 — A fraction-unit fallback for durations

The typed-duration grammar reads `3/8b` as `3 / (8b)`, which is a type error.
`params::parse_duration_seconds` first tries the typed grammar and, when it
fails on a value ending in `b`, `s`, or `ms`, re-reads the prefix as a scalar
expression and applies the unit (`(3/8) b`). This is used for `lfo period`,
`delay time`/`spread`, `chorus delay`, `compress attack`/`release`, and
`bus tail`, so the PLAN examples work while the typed grammar elsewhere is
unchanged.

## D8 — Unison is instantiated at bus render time

`bus unison=N` renders `N` fresh sub-voice states per voice. Sub-voice `k` gets
symmetric position `u_k = 2k/(N-1) - 1`, `$pitch` offset
`u_k * detune / 2 + (k >= 1 ? transpose : 0)`, initial-phase offset
`k * phase / N`, and output gains from the unity balance law at `u_k * spread`
divided by `N`. Modulatable tracks are shared (they are stateless value
functions); only algorithm state and phase differ.

## D9 — Tail termination uses a one-sample margin

Post-bus chains run through `active_end`, then feed silence until both channels
stay within `[-1e-5, 1e-5]` for `max(round(0.1*sr), max_chain_delay) + 1`
samples (or `active_end + tail`), and trailing silence is trimmed while keeping
at least every command's `active_end`. The `+ 1` covers a delay line whose
first echo lands exactly on the quiet-window boundary.

## D10 — `Render.samples` is channel-interleaved

`eval::Render.samples` is `frame_count * channels` interleaved samples
(`ch=2` is `[L0, R0, ...]`, `ch=1` is `0.5*(L+R)`); `wav` writes each sample
once and `playback` consumes `channels` samples per frame. The unit-test helper
`render_ok` prepends `ch=1` unless a score sets `ch`, so frame-count assertions
stay simple; dedicated tests exercise the stereo path.

## D11 — DSP scalar validation is eager

Materializing a block command runs `ResolvedSignal::validate_scalars_at` over
every pre-bus `mod` at every step and over every post-bus `mod` once, so a
scalar `1/0` or `1/&zero` in any DSP parameter fails deterministically at
compile time rather than only at render time.

## D12 — Block voice lifetime follows the `amp` and pre-bus `gain` envelopes (superseded by D13)

A block voice's rendered end is its gate plus the longest release among the
command `amp` and every `adsr` referenced by a pre-bus `gain level` expression
(each gain node's first parameter). Envelopes in other pre-bus parameters keep
evaluating through the voice but do not extend it, matching the `: sine` rule.

## D13 — Block voice lifetime follows pre-bus `gain` envelopes only (following `$amp`)

For block commands, a voice's rendered end is its gate plus the longest release
over ADSR envelopes referenced by pre-bus `gain level` expressions, walking
through `ResolvedSignal::VoiceAmp` (`$amp`) to include the command `amp`'s
release only when `$amp` is actually used in a pre-bus `gain`. An unused command
`amp=~env` does not extend voice lifetime (matching `PLAN.md` §3.4.4).
