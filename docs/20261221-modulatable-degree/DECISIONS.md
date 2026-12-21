# Decisions

This file records the design decisions that shape the implementation of this
milestone.

## Rules

- Deliberately separate from [`PHASES.md`](./PHASES.md) (ordered work) and
  [`DIARY.md`](./DIARY.md) (append-only progress log):
  - A **phase** is finished and then never changes.
  - A **decision** stays in force and is referenced by several phases until it
    is explicitly superseded.
  - `DIARY.md` records *that* a decision was resolved, not the decision itself.
- Decisions are never deleted. When a decision changes, mark the old one
  `superseded by Dn` and add a new decision entry.

## D1 — `degree` is a modulatable number parameter

`degree` is parsed with `Evaluator::parse_signal_param` and
`signal_expr::parse_signal_expr(..., allow_notes = false, ...)`, exactly like
`transpose`. It accepts fractional numbers, `&slots`, `~env`/`~adsr`, `~lfo`,
`~slide` (`<`/`>`) targets, arithmetic, and `.` rests, while note literals
remain `pitch`-only. The `pitch`/`degree` mutual exclusion and the
`ScopePolicy::LocalOnly` / `TIMING_BUILTINS` classification are unchanged.

## D2 — Fractional degrees interpolate in semitones, not scale steps

`scale::degree_f64_to_midi` linearly interpolates **MIDI semitones** between the
mapped values of `floor(degree)` and `floor(degree) + 1`. This makes `degree`
behave as a smooth pitch parameter: `degree=0.5` in C major is MIDI `61.0`
(the midpoint of `C4` and `D4`), not the midpoint of an abstract degree axis.
Integer degrees short-circuit to the exact `degree_to_midi` value, so
non-modulated scores keep bit-identical output. Degrees outside
`[-(2^53 - 1), 2^53 - 1]` (`MAX_EXACT_INT`) or non-finite degrees are rejected
with a range error.

## D3 — Pure degree expressions fold to MIDI at voice build time

`build_pitch_track` folds any purely scalar/slot `degree` expression—including
tied compound expressions such as `degree=&0+7`—directly to
`SignalTrack::Const` / `SignalTrack::Scalar` MIDI breakpoints. Only expressions
containing an envelope, LFO, voice binding, tap, or slide wrap in
`SignalTrack::Degree`, which maps to MIDI per sample. Non-modulated scores
therefore incur zero per-sample overhead, and `SignalTrack::Const` fast paths
in `$pitch` / `filter track=` keep working.

## D4 — Degree modulation never extends voice lifetime

As with `pitch`, envelopes and LFOs used only in `degree` do not extend a
voice's lifetime on their own. Voice lifetime continues to follow only the
amplitude path (`gain level=`, `osc amp=`, propagated taps/splits). Degree
envelopes still evaluate for as long as the voice remains alive.

## D5 — `tie` is the sole remaining `StepExpr` caller, so `StepExpr` is removed

With `degree` migrated to `SignalParam`, only `tie` used `StepExpr`, and
`parse_tie_expr` never produced `StepExpr::Rest`. `StepExpr` and
`parse_step_expr` are deleted, and `parse_tie_expr` now returns
`Result<Expr>`; `CommandRecipe::tie` is an `Expr`. This is an internal public
module update (`params` is `pub`); no external workspace callers existed.
