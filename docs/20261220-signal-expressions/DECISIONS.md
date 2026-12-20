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

## D1 — Colon definitions are sigiled

Slots are `&NAME:` and sources are `~NAME:`; a bare `NAME:` is a parse error
reserved for future instrument/effect blocks. Settings whose values contain a
colon keep parsing as settings because `=` precedes `:`.

## D2 — One general signal-expression grammar

`pitch`, `transpose`, and `amp` share a single expression AST and parser
(`src/signal.rs`) over numbers, note literals (pitch only), `&slots`, `~adsr`
envelopes, and `~slide` nodes. `expr::Expr` remains for scalar/slot-only
arithmetic (degree, durations, tie, adsr sustain).

## D3 — Slides bind tightly

A slide operator is part of a `primary`: `~glide<C4+&0` is `(~glide<C4)+&0`.
Compound targets require parentheses, and `~` is forbidden inside a target.

## D4 — Explicit `pitch` is direct MIDI

An explicit `pitch` expression evaluates directly with no implicit `+A4`
offset; note literals fold to MIDI values. Only an omitted `pitch` (with no
`degree`) defaults to `A4` (`69`).

## D5 — `transpose` is a modulatable signal

`transpose` is always added to the resolved pitch (from `pitch`, `degree`, or
the default) and accepts `~` sources, so degrees can be modulated.

## D6 — Voice lifetime is `gate + max(release)` over `amp` envelopes

Only `adsr` envelopes referenced in `amp` extend `voice.end`; pitch/transpose
envelopes keep evaluating while `amp` extends the voice.

## D7 — Two-layer division/non-finite validation

Pure scalar/slot subtrees and slide targets are validated eagerly during
materialization (including on rest and zero-sample steps); every `Div` and
every voice parameter is also checked per rendered sample.

## D8 — Per-parameter tied rests

On a tied rest, slots and slide targets of the resting parameter hold their
preceding values while `~adsr` envelopes in that parameter keep running and the
other parameters update normally. `amp` never rests (a `.` slot is `0.0`).

## D9 — Time-varying definitions are called signals

A `~NAME: adsr ...` / `~NAME: slide ...` definition is a **signal**, not a
“source”. The term “source” is reserved for the `.ln` source file and for the
source text of a variable/binding. This supersedes the “source” vocabulary used
in D1, D2, and D5 (and in the original `PLAN.md`), while their semantics are
unchanged.

Two modules share the term by concern:

- `src/signal.rs` owns the signal recipes (`Curve`, `EnvelopeRecipe`,
  `SlideRecipe`) and slide direction (`SlideDir`).
- `src/signal_expr.rs` owns the signal-expression grammar
  (`RawSignalExpr`, `parse_signal_expr`).

They are kept separate so the dependency graph stays acyclic: `signal` is a
leaf, `params` depends on `signal` (for `Curve`), and `signal_expr` depends on
`signal` (for `SlideDir`) and `params` (for note literals). Merging them would
create a `signal` ↔ `params` cycle unless the shared note-literal parser also
moved out of `params`.
