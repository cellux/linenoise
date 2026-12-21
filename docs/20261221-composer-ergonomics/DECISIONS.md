# Decisions

This file records the design decisions that shape the implementation of this
milestone.

## Rules

- Deliberately separate from [`PHASES.md`](./PHASES.md) (ordered work) and
  [`DIARY.md`](./DIARY.md) (append-only progress log).
- Decisions are never deleted. When a decision changes, mark the old entry
  `superseded by Dn` and add a new numbered decision entry.

## D1 — Raw `||` detection precedes whitespace stripping

`parse_slot_seq` trims the slot, then scans runs of `|` on the raw text before
it discards spaces. This is what keeps `| 0 1 | | 2 |` cycling: the separated
single barlines can never collapse into a raw `||`. A run of three or more is an
error, and a `||` that is not the final token is an error. The old single
trailing `|` ("hold the final value") meaning is deliberately broken and
migrated to `||`.

## D2 — Sustains store their carried value; `at` stays scalar

A `-` step stores the value it repeats at parse time, alongside a `sustain`
flag. `SlotSeq::at` therefore needs no backward walk, and only
`SlotSeq::is_sustain` is needed for auto-tie. Keeping `at` scalar let the
existing signal/slide/expression machinery keep consuming values unchanged;
typed durations and chords are read through `value_at`.

## D3 — `eval_timed` resolves slots to `Option<TimedValue>`

Array duration tokens (`[1/8b 250ms]`) must survive as typed values until the
command's `bpm` is known. The slot-resolver callback therefore returns
`Option<TimedValue>` instead of `Option<f64>`, and `TimedExpr::Slot` yields the
resolved `TimedValue` directly. DSP duration mods pre-convert typed steps to
plain seconds in `dsp_duration_slots`, because the runtime scalar track
evaluator consumes numbers, not units.

## D4 — Chords are a parser mode, not a general expression type

`allow_chords` is a separate flag from `allow_notes`: only top-level command
`pitch=`/`degree=` set it. Monophonic DSP parameters therefore reject chords by
construction. Chord parsing happens at the unary/atom boundary so a leading sign
binds to the first element (`-1,1,3,7`), and `,` binds tighter than `+ - * /`,
so `C3,E3,G3+12` is `Chord + 12`.

## D5 — One polyphonic source; lane expansion at build time

An expression may reference at most one chord source (a literal or one
chord-valued slot), checked per expression. A tie group expands into one voice
per lane; lane `j` reads component `j` of each chord value, and the existing
scalar track folds (`fold_add`, ...) broadcast the rest of the expression.
Non-rest steps tied together must share an arity, which preserves polyphonic
glides lane-to-lane.

## D6 — Pattern blocks inherit a `LocalFrame` chain

`: %name k=v` builds a `LocalFrame` from its overrides and threads it as a
`base_scope` into `prepare_command`; a command's own parameters wrap on top, so
inner bindings shadow `: %name` overrides while omitted parameters fall through.
Nested `: %other` calls inherit the caller's chain. `pitch`/`degree`/`tie` and
`GlobalOnly` builtins are rejected as overrides because they would ambiguously
collide with inner commands.

## D7 — `repeat N` rebuilds the pattern body N times

Because `Pattern`, `Voice`, `CommandMeta`, and `SignalTrack` are not `Clone`, the
commands are filled once against the pattern's logical length and then a
`0..repeat_count` loop rebuilds the voices/metas and pushes one `Pattern` per
repetition. Sequential pattern instances naturally advance `score_start`, so
`sync=free` signals run continuously while the new `sync=pattern` time
(`pattern_seconds`) resets.

## D8 — Reverb unity calibration and topology dispatch

The FDN and Dattorro wet taps carry an explicit calibration constant
(`FDN_WET_SCALE`, `DATTORRO_WET_SCALE`) tuned so stereo pink noise at the
reference setting yields wet RMS within ±1.5 dB of dry input. Both topologies
live behind one `ReverbState` enum selected by the static `type=` parameter, and
`level=` is a modulatable output gain applied after the topology. The Dattorro
per-half-loop decay gain (`10^(-3 T_half / decay)`) is computed from the actual
scaled half-loop duration so its RT60 matches the FDN rather than decaying twice
as fast.

## D9 — `Expr::Chord` carries slide-target polyphony

A slide target is parsed as a scalar `Expr`, so chord targets are represented by
adding one variant, `Expr::Chord(Vec<f64>)`, rather than changing the slide
target type. Scalar `Expr::eval` rejects chords; the new `Expr::eval_voices` is
the only chord-aware evaluator and is used solely for slide targets. `build_track`
evaluates a slide target once per lane and keeps component `lane`, so a
one-element (scalar) target broadcasts to every lane while a chord target glides
lane-for-lane. `literal_chord_len` descends into the target via `Expr::chord_len`,
so the existing single-source and arity checks treat a chord target exactly like
any other chord source.
